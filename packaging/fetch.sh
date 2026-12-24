#!/bin/bash
# Fetches what the build of a package needs. Runs inside the image that builds (packaging/build-packages.sh), as the only
# step with network; each thing is checked against a sum that the source tree has.
#
#   /src  the source tree    /packaging  this folder    /build  receives cargo/ and openssl/
set -euo pipefail

CARGO_HOME=/build/cargo cargo fetch --locked --manifest-path /src/Cargo.toml
/packaging/openssl/fetch.sh /build/openssl > /dev/null
