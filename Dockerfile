# A tiny image: the static binary plus nothing. Mount a deck at /deck
# (or bake one in a derived image) and `kubectl exec`/`docker run -it` into it.
FROM rust:1-alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY . .
RUN cargo build --release -p consolier

FROM gcr.io/distroless/static-debian12
COPY --from=build /src/target/release/consolier /usr/local/bin/consolier
ENV CONSOLIER_DECK=/deck
WORKDIR /deck
ENTRYPOINT ["/usr/local/bin/consolier"]
