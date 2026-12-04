FROM rust:1.85-slim AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/spoof /usr/local/bin/spoof
COPY static /app/static

ENV SPOOF_HOST=0.0.0.0
ENV SPOOF_PORT=8787

EXPOSE 8787
CMD ["spoof", "serve", "--host", "0.0.0.0", "--port", "8787"]
