# Run the same toolchain against the oldest glibc supported by the tarball.
# Only rustup is copied from the Rust image, never its libc or headers.
FROM rust:1-slim-bookworm AS bootstrap
FROM almalinux:9 AS build
RUN dnf -y --enablerepo=crb install gcc binutils lld glibc-devel libxkbcommon-devel \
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
ARG LILT_BUILD_COMMIT
RUN ./scripts/release.sh --portable && target/portable/lilt --help && target/portable/lilt-ui --help

# Reuse the exact toolchain and dependency cache for the distro package pair.
FROM build AS shared
# AlmaLinux 9's SQLite is too old for rusqlite 0.44. Link against a temporary
# shared library from the same locked crate, keeping the glibc 2.34 baseline.
# Only the two executables leave this stage. Packages require SQLite >= 3.45.3.
RUN mkdir /link && cc -O2 -fPIC -shared -Wl,-soname,libsqlite3.so.0 \
    /root/.cargo/registry/src/*/libsqlite3-sys-*/sqlite3/sqlite3.c \
    -o /link/libsqlite3.so.0 -lm -lpthread -ldl && ln -s libsqlite3.so.0 /link/libsqlite3.so
ENV SQLITE3_LIB_DIR=/link LD_LIBRARY_PATH=/link LIBSQLITE3_SYS_USE_PKG_CONFIG=1
RUN ./scripts/release.sh --portable && \
    readelf -d target/portable/lilt-ui | grep -F '[libsqlite3.so.0]' && \
    target/portable/lilt --help && target/portable/lilt-ui --help

FROM scratch AS system
COPY --from=shared /build/target/portable/ /

FROM scratch AS portable
COPY --from=build /build/target/portable/ /
