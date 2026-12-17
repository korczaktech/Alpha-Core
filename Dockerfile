FROM rust:1.88-bookworm AS construcao

WORKDIR /aplicacao

COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home alpha

WORKDIR /aplicacao

COPY --from=construcao /aplicacao/target/release/alpha-core /usr/local/bin/alpha-core

USER alpha

ENV BIND_ADDR=0.0.0.0:10000

EXPOSE 10000

CMD ["alpha-core"]
