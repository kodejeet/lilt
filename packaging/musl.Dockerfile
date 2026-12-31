# Build native musl Linux binaries on Alpine without glibc dependencies.
FROM alpine:latest AS build
RUN apk add --no-cache build-base pkgconfig libxkbcommon-dev curl ca-certificates binutils
RUN curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
ENV PATH="/root/.cargo/bin:${PATH}"
WORKDIR /build
COPY Cargo.lock Cargo.toml build.rs install.sh ./
COPY packaging/local.lilt.Launcher.desktop packaging/lilt.service ./packaging/
COPY packaging/autostart/local.lilt.Launcher.desktop ./packaging/autostart/
COPY .cargo/config.toml .cargo/config.toml
COPY scripts/check-portable.sh ./scripts/
COPY src ./src
ARG LILT_BUILD_COMMIT
RUN RUSTFLAGS="-Ctarget-feature=-crt-static" cargo build --locked --release --bins && \
    mkdir -p /out && \
    cp target/release/lilt target/release/lilt-ui /out/ && \
    ./scripts/check-portable.sh /out && \
    /out/lilt --help && /out/lilt-ui --help

FROM scratch
COPY --from=build /out/ /
