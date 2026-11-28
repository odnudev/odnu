# corral + Claude Code in one Linux container, for the real-agent trial.
#
#   docker build -t corral-trial -f docker/Dockerfile .
#   docker run -it --rm -v corral-home:/home/node corral-trial login     # once: log in, then /exit
#   docker run --rm -v corral-home:/home/node -v "${PWD}/trial-out:/out" corral-trial
#
# The login lives in the corral-home volume, so later runs skip it.

FROM rust:1-bookworm AS build
WORKDIR /src
# Only what the binary is built from, so editing the trial script doesn't recompile corral.
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN cargo build --release --locked

FROM node:22-bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends git python3 ca-certificates procps \
 && rm -rf /var/lib/apt/lists/*
RUN npm install -g @anthropic-ai/claude-code && npm cache clean --force
# After the agent's layer, so adding tools here doesn't change the Claude Code version.
RUN apt-get update && apt-get install -y --no-install-recommends curl tmux && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/corral /usr/local/bin/corral
COPY scripts /opt/corral/scripts
COPY examples /opt/corral/examples
COPY docker/entrypoint.sh /usr/local/bin/corral-trial
# The node image already has an unprivileged user; use it.
RUN chmod 755 /usr/local/bin/corral-trial \
 && mkdir -p /out && chown node /out
USER node
WORKDIR /home/node
ENV CORRAL_TRIAL_OUT=/out
ENTRYPOINT ["corral-trial"]
CMD ["trial"]
