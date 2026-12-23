# Build: the whole app (client files included) becomes one binary.
FROM rust:1-slim AS build
WORKDIR /app
COPY . .
RUN cargo build --release

# Run: only the binary.
FROM debian:bookworm-slim
COPY --from=build /app/target/release/{{name}} /usr/local/bin/app
ENV PORT=3000
EXPOSE 3000
CMD ["app"]
