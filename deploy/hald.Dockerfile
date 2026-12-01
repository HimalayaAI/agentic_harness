# Build: docker compose -f deploy/compose.yaml build   (context = repo root)
FROM rust:1.99-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p hald

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* && useradd -r -u 10001 hald
COPY --from=build /src/target/release/hald /usr/local/bin/hald
USER hald
ENV HALD_LISTEN=0.0.0.0:8787
EXPOSE 8787
ENTRYPOINT ["hald"]
CMD ["serve"]
