# Run the same toolchain against the oldest glibc supported by the tarball.
# Only rustup is copied from the Rust image, never its libc or headers.
FROM rust:1-slim-bookworm AS bootstrap
FROM almalinux:9 AS build
RUN dnf -y --enablerepo=crb install gcc binutils glibc-devel libxkbcommon-devel \
      pkgconf-pkg-config ca-certificates && dnf clean all
COPY --from=bootstrap /usr/local/cargo/bin/rustup /usr/local/bin/rustup
RUN ln -s rustup /usr/local/bin/cargo && ln -s rustup /usr/local/bin/rustc && \
    rustup toolchain install nightly --profile minimal --component rust-src --no-self-update
WORKDIR /build
COPY Cargo.lock Cargo.toml build.rs install.sh ./
COPY packaging/local.lilt.Launcher.desktop packaging/lilt.service ./packaging/
COPY packaging/autostart/local.lilt.Launcher.desktop ./packaging/autostart/
COPY .cargo/config.toml .cargo/config.toml
COPY scripts/release.sh scripts/check-portable.sh ./scripts/
COPY src ./src
RUN ./scripts/release.sh --portable && target/portable/lilt --help && target/portable/lilt-ui --help

FROM scratch
COPY --from=build /build/target/portable/ /
