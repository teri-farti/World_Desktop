FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY core/ core/
COPY server/wd-signaling/ server/wd-signaling/
RUN cargo build --locked --release -p wd-signaling

FROM debian:bookworm-slim
COPY --from=build /src/target/release/wd-signaling /usr/local/bin/wd-signaling
USER 65532:65532
ENV WD_BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/wd-signaling"]
