# Odnu on your phone

`odnu phone` puts your agents on your phone: a page with what needs you, every terminal,
and each turn to keep or undo.

![Three screens of the page. The first says that claude needs you, asking to run python3 -m pytest -q, over two projects and what each agent in them does. The second is that agent's terminal, Claude Code with its question and its four answers, over buttons for them and a box to write in. The third is a turn that a reviewer called a problem, with the file it removed and what it ran, over Undo and Keep.](phone.png)

The page comes from the Odnu on your computer. Nothing of yours goes through a server of
ours, and none of it is on the internet: your phone reaches your computer over a private
network of your own.

## Setting it up

You need [Tailscale](https://tailscale.com/download), free for personal use, on the
computer and on the phone, signed in to the same account on both. Then, in a shell on
the computer:

```console
$ odnu phone
Tailscale can carry Odnu's page to your own devices, and to nobody else:

  tailscale serve --bg --https=443 http://127.0.0.1:7501

Set that up now? [Y/n]
```

Say yes, and scan the code it shows with the phone's camera. Tap **Pair this phone** on
the page that opens. To keep it like any app, choose *Add to Home screen* in the
browser's menu. On an iPhone do that first, and type the code in the app it makes: what
Safari keeps, an app on the Home Screen can't see.

- The first time, Tailscale may show a link to open once: it turns on HTTPS for your
  network. That page offers Funnel with it, ticked: untick it, as Funnel is for showing
  things to the whole internet. With HTTPS on, your computer's name in that network
  (`box.tail1234.ts.net`) is in the public list every certificate goes into. The name,
  and nothing else: only your own devices can open it.
- On Linux, Tailscale wants `sudo`, or `sudo tailscale set --operator=$USER` once. It
  says so; then run `odnu phone` again.
- On WSL, Tailscale runs in Windows, not in WSL. Odnu finds it there, and Windows
  reaches Odnu in WSL as long as `localhostForwarding` isn't off in `.wslconfig`.
- For another phone, run `odnu phone` again.

The computer has to be on and awake for the page to open.
[`odnu server autostart`](quick-start.md) has Odnu there after a restart, and on WSL
keeps it there with no window open.

## What you can do there

- **Now** starts with what needs you: a question or a permission prompt, in the agent's
  own words. Below it is each project, and what every agent in it is doing.
- **A terminal** shows its screen as it is, live, and scrolls back. The row of keys has
  what agents ask for: `Esc`, `1` to `4`, the arrows, Enter, Tab and Ctrl-C. The box
  below is for messages: write one and send it, and with nothing in it the button
  presses Enter. The menu has the web addresses on the screen, whole, for when an agent
  wants you to sign in. One whose program ended can be started again.
- **Turns** has the review queue: each turn that waits for you, with what a review said
  of it, then the ones undone and kept lately. Undo, Redo and Keep are there, and a
  turn's own page shows what it changed, line by line, and what it ran. An undo that
  would go over later changes says so, and asks first. When a project's
  [reviewer](reviewer-agent.md) has stopped, it says so there, and starts it again.
- **New** starts an agent, or a shell, in a project that has something running or a
  folder you write, in a [worktree](worktrees.md) of its own if you like.

**A terminal is one screen, wherever you look at it.** While the phone shows one, it has
the phone's width, and its pane on the computer says so beside it. It goes back to the
size it had as soon as you leave it on the phone, or lock the phone. Click, scroll or
type in the pane on the computer, and it has its full size there at once; touch it on
the phone, and it is the phone's again. An agent that fills the screen, as Claude Code
does, keeps its conversation to itself, so a finger turns the mouse wheel for it: what
you scroll to on the phone is what the computer shows too.

## Who can use it

A phone gets in once, with a code from `odnu phone`: eight characters, good for ten
minutes, for one phone and for five tries. It then keeps a key of its own, and Odnu keeps
what it takes to know that key, not the key.

**A paired phone can do what you can do at the computer.** It types into terminals, a
shell included. So lock the phone, and unpair one you lose, from the computer or from
another phone:

```console
$ odnu phone ls
The page is on, at https://box.tail1234.ts.net
p1   Pixel 9                      paired 3d ago, open now
p2   iPad                         paired 40d ago, seen 12d ago
$ odnu phone unpair iPad
iPad is unpaired, from now.
```

It is out at once, whatever it had open. A phone that hasn't been seen for 90 days is
forgotten by itself. When one is paired, the computer shows a notification, in case it
wasn't you. An agent can't pair one: `odnu phone` refuses in an agent's terminal, though
[nothing stops a program that runs as you](https://github.com/odnudev/odnu/blob/main/SECURITY.md)
and means to.

`odnu phone log` lists what phones did: typed, pressed, kept, undid. It has how much was
typed, not what.

`odnu phone off` turns the page off, and has Tailscale stop carrying it. The phones stay
paired for the next `odnu phone`.

## How it is kept private

- Odnu serves the page to its own machine and no other (`127.0.0.1`, port 7501, or
  `--port`). Another device reaches it only through what you put in front of it.
- Tailscale carries it to the devices of your own network, encrypted all the way, with
  a certificate of its own. It can also show a port to the whole internet (Funnel):
  Odnu refuses whatever comes that way.
- The page answers only to requests it made itself, at its own address: a site open in
  the same browser can't use it. It loads nothing from anywhere else, and what a
  terminal prints is only ever text on it.

[Security](https://github.com/odnudev/odnu/blob/main/SECURITY.md) has more on what a
phone adds, and what Odnu writes to disk.

## Another private network

Put anything you like in front of `http://127.0.0.1:7501` that serves it over HTTPS to
your devices alone, and give Odnu the address it has there:

```sh
odnu phone --url https://odnu.home.example
```

It must pass the `Host` header on as it came, and must not be open to the internet: Odnu
can tell with Tailscale, and not with others.

## Not yet

- **No notifications of its own.** Until it has them, a `command` under
  [`[notify]`](notifications.md) can reach your phone.
- The app has no lock of its own, besides the phone's.
- The terminals of [other machines](other-machines.md) aren't on it: run `odnu phone`
  on each.
