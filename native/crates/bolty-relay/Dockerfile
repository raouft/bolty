# Build from native/: docker build -f crates/bolty-relay/Dockerfile .
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p bolty-relay

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/bolty-relay /usr/local/bin/bolty-relay
ENV BOLTY_RELAY_DATABASE=/data/bolty-relay.db
VOLUME /data
EXPOSE 8790
ENTRYPOINT ["bolty-relay"]
