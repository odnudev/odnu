//! A notification on a phone that isn't looking: Web Push, the way every site has. The
//! phone's browser gives the page an address at its maker's push service (Google's for
//! Chrome, Apple's for Safari, Mozilla's for Firefox) and two keys; Odnu encrypts what it
//! has to say for those keys (RFC 8291), so that the service carries what it can't read,
//! signs the request with a key of its own (RFC 8292), so that nobody else can send with
//! that address, and has `curl` post it.

use base64::Engine;
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use ring::{aead, agreement, digest, hkdf};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

/// Every message is this long before it is encrypted, whatever it says: how long it is
/// tells the service nothing. Push services take 4,096 bytes with the rest.
const PADDED: usize = 2048;
/// How long a service keeps a message for a phone it can't reach now: a night.
const KEPT_FOR_S: u64 = 12 * 3600;
/// How long a signature is good for: a service refuses one for more than a day.
const SIGNED_FOR_S: u64 = 12 * 3600;
/// Whom a push service would write to about messages it has trouble with.
const CONTACT: &str = "https://odnu.dev";
const WITHIN: Duration = Duration::from_secs(20);

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::URL_SAFE_NO_PAD
}

/// Where a phone's browser takes messages, as its `PushSubscription` says it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Subscription {
    pub endpoint: String,
    pub keys: Keys,
}

/// The phone's own keys, in base64url: a P-256 public key, and a secret.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Keys {
    pub p256dh: String,
    pub auth: String,
}

impl Subscription {
    /// Whether it is one Odnu can send to: an address over https (or on this machine,
    /// for tests) with nothing in it that means more to curl, and keys that are keys.
    pub fn check(&self) -> Result<(), String> {
        let at = &self.endpoint;
        let here = ["http://127.0.0.1:", "http://localhost:"];
        let far = at.strip_prefix("https://").unwrap_or("");
        let plain = |c: char| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '\'' | '`');
        if (far.is_empty() || far.starts_with('/')) && !here.iter().any(|h| at.starts_with(h))
            || at.len() > 2048
            || !at.chars().all(plain)
        {
            return Err("that isn't a push service's address".into());
        }
        self.opened().map(|_| ())
    }

    fn opened(&self) -> Result<(Vec<u8>, Vec<u8>), String> {
        let bytes = |s: &str| b64().decode(s.trim_end_matches('=')).unwrap_or_default();
        let (key, secret) = (bytes(&self.keys.p256dh), bytes(&self.keys.auth));
        if key.len() != 65 || key[0] != 4 || secret.len() != 16 {
            return Err("those aren't a browser's keys".into());
        }
        Ok((key, secret))
    }

    /// The service it is at: what a signature is for.
    fn service(&self) -> &str {
        let from = self.endpoint.find("://").map_or(0, |i| i + 3);
        let to = self.endpoint[from..].find('/');
        to.map_or(&self.endpoint, |i| &self.endpoint[..from + i])
    }
}

/// Odnu's own key for this, whose public half a browser is given when it subscribes.
pub struct Signer {
    pair: EcdsaKeyPair,
}

impl Signer {
    /// A new key, as it is kept.
    pub fn make() -> Result<String, String> {
        let made =
            EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
                .map_err(|_| "no random numbers here".to_string())?;
        Ok(b64().encode(made.as_ref()))
    }

    pub fn from(kept: &str) -> Result<Signer, String> {
        let broken = || "the key phones know Odnu by is broken".to_string();
        let bytes = b64().decode(kept).map_err(|_| broken())?;
        let pair = EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            &bytes,
            &SystemRandom::new(),
        )
        .map_err(|_| broken())?;
        Ok(Signer { pair })
    }

    pub fn public(&self) -> String {
        b64().encode(self.pair.public_key().as_ref())
    }

    /// The `Authorization` for a message to `service`, at `now_s`.
    fn signed(&self, service: &str, now_s: u64) -> Result<String, String> {
        let part = |v: serde_json::Value| b64().encode(v.to_string());
        let said = format!(
            "{}.{}",
            part(json!({"typ": "JWT", "alg": "ES256"})),
            part(json!({"aud": service, "exp": now_s + SIGNED_FOR_S, "sub": CONTACT})),
        );
        let signature = self
            .pair
            .sign(&SystemRandom::new(), said.as_bytes())
            .map_err(|_| "couldn't sign it".to_string())?;
        let signature = b64().encode(signature.as_ref());
        Ok(format!("vapid t={said}.{signature}, k={}", self.public()))
    }
}

struct Len(usize);

impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

/// `N` bytes made from `secret` and `salt`, for one use (`info`).
fn derived<const N: usize>(salt: &[u8], secret: &[u8], info: &[&[u8]]) -> [u8; N] {
    let mut out = [0; N];
    hkdf::Salt::new(hkdf::HKDF_SHA256, salt)
        .extract(secret)
        .expand(info, Len(N))
        .and_then(|okm| okm.fill(&mut out))
        .expect("a key's length is one HKDF can make");
    out
}

/// The body of a push message (RFC 8188's one record, with RFC 8291's keys): `said`,
/// for the phone with key `theirs` and secret `auth`, from the key `ours` made for this
/// message alone, which with theirs makes `shared`.
fn sealed(
    said: &[u8],
    (theirs, auth): (&[u8], &[u8]),
    ours: &[u8],
    shared: &[u8],
    salt: [u8; 16],
    padded: usize,
) -> Result<Vec<u8>, String> {
    let secret: [u8; 32] = derived(auth, shared, &[b"WebPush: info\0", theirs, ours]);
    let key: [u8; 16] = derived(&salt, &secret, &[b"Content-Encoding: aes128gcm\0"]);
    let nonce: [u8; 12] = derived(&salt, &secret, &[b"Content-Encoding: nonce\0"]);
    // A 2 ends what is said in the last record, and zeros fill it up.
    let mut record = said.to_vec();
    record.push(2);
    record.resize(record.len().max(padded), 0);
    let key = aead::UnboundKey::new(&aead::AES_128_GCM, &key).map_err(|_| "no key".to_string())?;
    aead::LessSafeKey::new(key)
        .seal_in_place_append_tag(
            aead::Nonce::assume_unique_for_key(nonce),
            aead::Aad::empty(),
            &mut record,
        )
        .map_err(|_| "couldn't encrypt it".to_string())?;
    let mut body = salt.to_vec();
    body.extend(4096u32.to_be_bytes());
    body.push(ours.len() as u8);
    body.extend(ours);
    body.extend(record);
    Ok(body)
}

/// `said` for the phone that `to` belongs to: nobody else can read it.
fn message(to: &Subscription, said: &[u8]) -> Result<Vec<u8>, String> {
    let (theirs, auth) = to.opened()?;
    let none = |_| "no random numbers here".to_string();
    let random = SystemRandom::new();
    let ours =
        agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &random).map_err(none)?;
    let public = ours.compute_public_key().map_err(none)?;
    let mut salt = [0; 16];
    random.fill(&mut salt).map_err(none)?;
    agreement::agree_ephemeral(
        ours,
        &agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &theirs),
        |shared| {
            sealed(
                said,
                (&theirs, &auth),
                public.as_ref(),
                shared,
                salt,
                PADDED,
            )
        },
    )
    .map_err(|_| "that phone's key is no key".to_string())?
}

/// How sending went.
#[derive(Debug, PartialEq)]
pub enum Went {
    Out,
    /// The browser gave the address up: nothing sent there arrives any more.
    Gone,
    Wrong(String),
}

/// Send `said`. A message about the same thing (`about`) that the phone hasn't had yet is
/// replaced: the service is given a name for it that says nothing to anyone else.
pub async fn send(
    signer: &Signer,
    to: &Subscription,
    said: &serde_json::Value,
    about: &str,
) -> Went {
    let ready = || {
        let body = message(to, said.to_string().as_bytes())?;
        let signed = signer.signed(to.service(), crate::proto::now_ms() / 1000)?;
        let (_, secret) = to.opened()?;
        let topic = digest::digest(&digest::SHA256, &[&secret, about.as_bytes()].concat());
        Ok((body, signed, b64().encode(&topic.as_ref()[..18])))
    };
    let (body, signed, topic) = match ready() {
        Ok(ready) => ready,
        Err(why) => return Went::Wrong(why),
    };
    match post(&to.endpoint, &signed, &topic, body).await {
        Ok((200..=299, _)) => Went::Out,
        Ok((404 | 410, _)) => Went::Gone,
        Ok((status, said)) => Went::Wrong(format!("the push service answered {status} {said}")),
        Err(why) => Went::Wrong(why),
    }
}

/// A POST with curl, and the status and the first words it was answered with. The address
/// and the signature go to curl on its standard input, not on its command line, which
/// every user of this machine can read, and the body through a pipe of its own (on
/// Windows, a file of this user's own).
async fn post(
    endpoint: &str,
    signed: &str,
    topic: &str,
    body: Vec<u8>,
) -> Result<(u16, String), String> {
    let failed = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::NotFound => "that takes `curl`, which isn't on this computer".into(),
        _ => format!("curl: {e}"),
    };
    let body = Body::new(&body).map_err(failed)?;
    // Urgent, or a phone that sleeps hears of it when it next wakes by itself.
    let asked = format!(
        "url = \"{endpoint}\"\nheader = \"Authorization: {signed}\"\n\
         header = \"Content-Encoding: aes128gcm\"\n\
         header = \"Content-Type: application/octet-stream\"\n\
         header = \"TTL: {KEPT_FOR_S}\"\nheader = \"Urgency: high\"\n\
         header = \"Topic: {topic}\"\n"
    );
    let within = WITHIN.as_secs().to_string();
    let mut curl = tokio::process::Command::new("curl");
    curl.args(["-q", "-sS", "--max-time", &within])
        .args(["-w", "\n%{http_code}", "--data-binary"])
        .arg(body.arg())
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    body.hand_to(&mut curl);
    let mut child = curl.spawn().map_err(failed)?;
    #[cfg(unix)]
    drop(body);
    let mut stdin = child.stdin.take().expect("it was piped");
    stdin.write_all(asked.as_bytes()).await.map_err(failed)?;
    drop(stdin);
    let out = tokio::time::timeout(WITHIN + Duration::from_secs(5), child.wait_with_output())
        .await
        .map_err(|_| "the push service didn't answer".to_string())?
        .map_err(failed)?;
    let answer = String::from_utf8_lossy(&out.stdout);
    let (said, status) = answer.rsplit_once('\n').unwrap_or_default();
    match status.parse() {
        Ok(status @ 100..) if out.status.success() => Ok((status, first_words(said))),
        _ => Err(first_words(&String::from_utf8_lossy(&out.stderr))),
    }
}

/// Where curl reads a message's body from: a pipe, which stays open past the exec in curl
/// alone. A pipe has room for all of it (it is under 4,096 bytes), so nothing waits.
#[cfg(unix)]
struct Body(std::io::PipeReader);

#[cfg(unix)]
impl Body {
    fn new(body: &[u8]) -> std::io::Result<Body> {
        use std::io::Write;
        let (out, mut into) = std::io::pipe()?;
        into.write_all(body)?;
        Ok(Body(out))
    }

    fn arg(&self) -> String {
        use std::os::fd::AsRawFd;
        format!("@/dev/fd/{}", self.0.as_raw_fd())
    }

    fn hand_to(&self, curl: &mut tokio::process::Command) {
        use std::os::fd::AsRawFd;
        let from = self.0.as_raw_fd();
        unsafe {
            curl.pre_exec(move || match libc::fcntl(from, libc::F_SETFD, 0) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
    }
}

/// On Windows, a file in Odnu's own folder, gone once curl has read it.
#[cfg(windows)]
struct Body(std::path::PathBuf);

#[cfg(windows)]
impl Body {
    fn new(body: &[u8]) -> std::io::Result<Body> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = crate::paths::runtime_dir();
        let path = dir.join(format!("push-{}-{n}.body", std::process::id()));
        crate::paths::write_private(&path, body)?;
        Ok(Body(path))
    }

    fn arg(&self) -> String {
        format!("@{}", self.0.display())
    }

    fn hand_to(&self, _: &mut tokio::process::Command) {}
}

#[cfg(windows)]
impl Drop for Body {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The first line that says something, cut short, as text and nothing else.
fn first_words(said: &str) -> String {
    let line = said.lines().map(str::trim).find(|l| !l.is_empty());
    let plain = |c: &char| !c.is_control();
    line.unwrap_or("").chars().filter(plain).take(160).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &str) -> Vec<u8> {
        b64().decode(text).unwrap()
    }

    /// The example of RFC 8291, section 5 and appendix A: with its key for this message
    /// and its salt, the body is the RFC's own.
    #[test]
    fn a_message_is_sealed_as_the_rfcs_own_example_is() {
        let to = Subscription {
            endpoint: "https://push.example.net/push/JzLQ3raZJfFBR0aqvOMsLrt54w4rJUsV".into(),
            keys: Keys {
                p256dh: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4".into(),
                auth: "BTBZMqHH6r4Tts7J_aSIgg".into(),
            },
        };
        let (theirs, auth) = to.opened().unwrap();
        let ours = bytes(
            "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
        );
        let shared = bytes("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs");
        let salt: [u8; 16] = bytes("DGv6ra1nlYgDCS1FRnbzlw").try_into().unwrap();
        let said = b"When I grow up, I want to be a watermelon";
        let body = sealed(said, (&theirs, &auth), &ours, &shared, salt, 0).unwrap();
        assert_eq!(
            b64().encode(&body),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml\
             mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT\
             pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
        assert_eq!(to.service(), "https://push.example.net");
    }

    #[test]
    fn a_message_says_nothing_by_its_length_and_fits_a_push_service() {
        let phone =
            agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &SystemRandom::new())
                .unwrap();
        let to = Subscription {
            endpoint: "https://push.example.net/x".into(),
            keys: Keys {
                p256dh: b64().encode(phone.compute_public_key().unwrap().as_ref()),
                auth: b64().encode([7; 16]),
            },
        };
        let (short, long) = (
            message(&to, b"a").unwrap(),
            message(&to, &[b'a'; 1500]).unwrap(),
        );
        assert_eq!(short.len(), long.len());
        assert!(long.len() <= 4096, "{}", long.len());
        assert_ne!(
            short[..16],
            message(&to, b"a").unwrap()[..16],
            "a salt of its own"
        );
    }

    #[test]
    fn a_signature_is_for_one_service_and_checks_out_with_the_public_key() {
        let signer = Signer::from(&Signer::make().unwrap()).unwrap();
        let said = signer.signed("https://push.example.net", 1_000).unwrap();
        let (token, public) = said
            .strip_prefix("vapid t=")
            .and_then(|s| s.split_once(", k="))
            .unwrap();
        assert_eq!(public, signer.public());
        let (signed, signature) = token.rsplit_once('.').unwrap();
        ring::signature::UnparsedPublicKey::new(
            &ring::signature::ECDSA_P256_SHA256_FIXED,
            bytes(public),
        )
        .verify(signed.as_bytes(), &bytes(signature))
        .expect("signed with that key");
        let claims: serde_json::Value =
            serde_json::from_slice(&bytes(signed.split_once('.').unwrap().1)).unwrap();
        assert_eq!(
            claims,
            json!({"aud": "https://push.example.net", "exp": 44_200, "sub": "https://odnu.dev"})
        );
        assert!(Signer::from("no key").is_err());
    }

    #[test]
    fn only_a_browsers_address_and_keys_are_taken() {
        let good = Subscription {
            endpoint: "https://fcm.googleapis.com/fcm/send/abc:DEF_-1".into(),
            keys: Keys {
                p256dh: b64().encode([&[4u8][..], &[1; 64]].concat()),
                auth: b64().encode([2; 16]),
            },
        };
        assert_eq!(good.check(), Ok(()));
        for endpoint in [
            "",
            "https://",
            "https:///x",
            "http://push.example.net/x",
            "file:///etc/passwd",
            "https://push.example.net/x\nurl = \"file:///etc/passwd",
            "https://push.example.net/\"",
            "https://push.example.net/a b",
        ] {
            let bad = Subscription {
                endpoint: endpoint.into(),
                ..good.clone()
            };
            assert!(bad.check().is_err(), "{endpoint:?}");
        }
        for (p256dh, auth) in [
            ("", ""),
            ("AAAA", good.keys.auth.as_str()),
            (good.keys.p256dh.as_str(), "AA"),
        ] {
            let bad = Subscription {
                keys: Keys {
                    p256dh: p256dh.into(),
                    auth: auth.into(),
                },
                ..good.clone()
            };
            assert!(bad.check().is_err(), "{p256dh:?} {auth:?}");
        }
    }
}
