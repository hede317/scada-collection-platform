# 多阶段构建：最终镜像只保留 scada-server 与场景配置
FROM rust:1.96-slim AS builder

RUN apt-get update \
    && apt-get install -y --no-install-recommends pkg-config libssl-dev \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p scada-server

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/scada-server /usr/local/bin/scada-server
COPY configs ./configs

ENV RUST_LOG=info
EXPOSE 8080

ENTRYPOINT ["scada-server"]