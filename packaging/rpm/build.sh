#!/bin/bash
# Builds the .rpm. Runs inside the image of Containerfile (packaging/build-packages.sh starts it).
#
#   /my-mail.tar  the commit     /build  Cargo's folders, kept between runs     /packages  receives the .rpm
set -euo pipefail

export CARGO_HOME=/build/cargo CARGO_TARGET_DIR=/build/target CARGO_INCREMENTAL=0
top=$(mktemp -d)
trap 'rm -rf "$top"' EXIT
mkdir -p "$top/SOURCES"
cp /my-mail.tar "$top/SOURCES/"

# The only step that uses the network; every package is checked against Cargo.lock.
cargo fetch --locked --manifest-path /src/Cargo.toml

# Built where it always is: the folder is part of what the compiler writes.
rm -rf /build/rpm
rpmbuild -bb /packaging/rpm/my-mail.spec \
  --define "_topdir $top" --define "_builddir /build/rpm" --define "_rpmdir $top/RPMS" \
  --define "app_version $VERSION" --define "commit_time $SOURCE_DATE_EPOCH" --define "packaging /packaging" \
  --define "_buildhost my-mail" --define "use_source_date_epoch_as_buildtime 1" \
  --define "clamp_mtime_to_source_date_epoch 1" --define "source_date_epoch_from_changelog 0"
cp "$top"/RPMS/x86_64/my-mail-*.rpm /packages/
rpmlint --config /packaging/rpm/rpmlint.toml /packages/my-mail-*.rpm

if [[ ${WITH_TESTS:-0} == 1 ]]; then
  # In a folder of their own: they build the app with its test hooks.
  cd /src
  CARGO_TARGET_DIR=/build/tests QMAKE=/usr/bin/qmake6 cargo test --release --locked -p my-mail --no-run --test app --test reading
fi
