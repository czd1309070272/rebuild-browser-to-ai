FROM node:24-bookworm-slim AS web
WORKDIR /app
COPY web/package*.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1.97-bookworm AS server
WORKDIR /app
COPY Cargo.toml Cargo.lock schema.sql ./
COPY src/ src/
RUN cargo build --locked --release -j 2

FROM debian:bookworm-slim
WORKDIR /app
COPY --from=server /app/target/release/aib-hub /app/aib-hub
COPY --from=web /app/dist web/dist
USER 65532:65532
ENTRYPOINT ["/app/aib-hub"]
