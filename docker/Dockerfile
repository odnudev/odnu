# Odnu + Claude Code in one Linux container, for the real-agent trial.
#
#   docker build -t odnu-trial -f docker/Dockerfile .
#   docker run -it --rm -v odnu-home:/home/node odnu-trial login     # once: log in, then /exit
#   docker run --rm -v odnu-home:/home/node -v "${PWD}/trial-out:/out" odnu-trial
#
# The login lives in the odnu-home volume, so later runs skip it.

FROM rust:1-bookworm AS build
WORKDIR /src
# Only what the binary is built from, so editing the trial script doesn't recompile Odnu.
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
COPY --from=build /src/target/release/odnu /usr/local/bin/odnu
COPY scripts /opt/odnu/scripts
COPY examples /opt/odnu/examples
COPY docker/entrypoint.sh /usr/local/bin/odnu-trial
# The node image already has an unprivileged user; use it.
RUN chmod 755 /usr/local/bin/odnu-trial \
 && mkdir -p /out && chown node /out
USER node
WORKDIR /home/node
ENV ODNU_TRIAL_OUT=/out
ENTRYPOINT ["odnu-trial"]
CMD ["trial"]
