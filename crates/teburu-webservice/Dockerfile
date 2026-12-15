# syntax=docker/dockerfile:1
# Build from the repository root:
#   docker build -f crates/teburu-webservice/Dockerfile -t teburu-webservice-example .
FROM rust:1.100.1-slim-bookworm AS builder
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p teburu-webservice

FROM debian:bookworm-slim AS runtime
WORKDIR /app
COPY --from=builder /src/target/release/teburu-webservice /usr/local/bin/teburu-webservice
COPY --from=builder /src/LICENSE /app/LICENSE
ENV TEBURU_WS_BIND=0.0.0.0:8080
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/teburu-webservice"]
