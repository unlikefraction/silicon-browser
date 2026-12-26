# The server in a pod, and next to it the program that copies the old SQLite records to Postgres.
# Nothing else: no shell, no Node, no web pages. deploy/pods/README.md explains how to use it.
# These two belong together: a program built on Debian 13 does not start on 12.
FROM rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
RUN cargo build --release --locked \
        -p silicon-browser-backend --bin silicon-browser-backend \
        -p silicon-browser-move-data --bin move-data \
    && install -D target/release/silicon-browser-backend /out/server \
    && install -D target/release/move-data /out/move-data

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /out/server /server
COPY --from=build /out/move-data /move-data
EXPOSE 8080
ENTRYPOINT ["/server"]
