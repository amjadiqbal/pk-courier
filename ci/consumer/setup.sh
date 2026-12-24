#!/usr/bin/env bash
# Install the packaged crate (exactly what `cargo package` ships) into a fresh
# laravel/rust skeleton app and add the routes and test from this folder.
# Usage: ci/consumer/setup.sh <unpacked-crate-dir> <app-dir>
set -euo pipefail
crate_dir=$(cd "$1" && pwd)
app_dir=$2
here=$(cd "$(dirname "$0")" && pwd)

git clone --depth 1 --branch 0.x https://github.com/laravel/rust "$app_dir"
cd "$app_dir"

cat >> Cargo.toml <<EOF

[dependencies.pk-courier]
path = "$crate_dir"
features = ["laravel"]
EOF

cp "$here/courier.rs" src/routes/courier.rs
cp "$here/courier_test.rs" tests/pk_courier.rs

# Register the routes module and mount it in the api group.
python3 - <<'PY'
import pathlib, re
routes = pathlib.Path("src/routes")
mod = routes / "mod.rs"
if mod.exists():
    mod.write_text(mod.read_text() + "\npub mod courier;\n")
else:
    lib = pathlib.Path("src/routes.rs")
    lib.write_text(lib.read_text() + "\npub mod courier;\n")
api = routes / "api.rs"
s = api.read_text()
s = s.replace("pub fn routes(route: &mut Router) {", "pub fn routes(route: &mut Router) {\n    crate::routes::courier::routes(route);", 1)
api.write_text(s)
app = pathlib.Path("src/app.rs")
s = app.read_text()
s = s.replace("Application::configure()", "Application::configure()\n        .with_providers(|providers| {\n            providers.add(pk_courier::laravel::PkCourierServiceProvider::new());\n        })", 1)
app.write_text(s)
PY
grep -n "courier" src/app.rs src/routes/api.rs
