#!/usr/bin/env bash
#
# Audit third-party license metadata for the Rust workspaces and the npm
# dependency tree.
#
# Usage:
#   ./scripts/check-licenses.sh
#   LICENSE_REPORT_ALL=1 ./scripts/check-licenses.sh   # list allowed packages too
#   STRICT_LICENSES=1 ./scripts/check-licenses.sh      # fail on review/unknown
#
# Exit codes:
#   0  no denied licenses (review/unknown are reported but allowed by default)
#   1  a denied license was found, or STRICT_LICENSES=1 with review/unknown
#   2  the scan could not run (missing tool / metadata failure)
#
# This is a metadata audit, not legal advice. It does not replace a full
# dependency review, copyright-notice collection, or patent analysis.

set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

STRICT="${STRICT_LICENSES:-0}"
REPORT_ALL="${LICENSE_REPORT_ALL:-0}"

if ! command -v python3 >/dev/null 2>&1; then
  echo "error: python3 is required" >&2
  exit 2
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo is required" >&2
  exit 2
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/android-desktop-licenses.XXXXXX")"
cleanup() { rm -rf "$TMP_DIR"; }
trap cleanup EXIT

# License expression parser/scorer. Input: cargo metadata JSON or a JSON object
# with a "packages" array. Output: human report + a SUMMARY line.
PYTHON_SCAN="$(cat <<'PY'
import json
import re
import sys

label = sys.argv[1]
report_all = sys.argv[2] == "1"

ALLOWED = {
    "MIT", "MIT-0", "Apache-1.1", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause",
    "ISC", "Zlib", "0BSD", "Unlicense", "CC0-1.0", "Unicode-3.0",
    "Unicode-DFS-2016", "BSL-1.0", "Artistic-2.0", "PostgreSQL", "Python-2.0",
    "OpenSSL", "LLVM-exception", "WTFPL", "X11", "BlueOak-1.0.0",
}
REVIEW = {
    "MPL-2.0", "MPL-1.1", "EPL-1.0", "EPL-2.0", "CDDL-1.0", "CDDL-1.1",
    "LGPL-2.0-only", "LGPL-2.0-or-later", "LGPL-2.1-only", "LGPL-2.1-or-later",
    "LGPL-3.0-only", "LGPL-3.0-or-later",
    "GFDL-1.3-only", "GFDL-1.3-or-later", "CC-BY-4.0", "CC-BY-3.0",
    "CC-BY-SA-4.0", "CC-BY-SA-3.0", "BSD-4-Clause", "MIT-feh",
}
DENIED = {
    "GPL-1.0-only", "GPL-1.0-or-later", "GPL-2.0-only", "GPL-2.0-or-later",
    "GPL-3.0-only", "GPL-3.0-or-later", "AGPL-3.0", "SSPL-1.0", "BUSL-1.1",
    "Commons-Clause", "CC-BY-NC-4.0", "CC-BY-NC-SA-4.0", "UNLICENSED",
}

# 0 allow, 1 review, 2 unknown, 3 deny
NAMES = {0: "ALLOW", 1: "REVIEW", 2: "UNKNOWN", 3: "DENY"}
WORST = 0


def tokenize(expr):
    # Normalize legacy npm forms: "MIT/Apache-2.0" is a dual license.
    expr = expr.replace("/", " OR ")
    return re.findall(r"\(|\)|\bAND\b|\bOR\b|\bWITH\b|[A-Za-z0-9.+\-]+", expr)


def atom_value(token):
    token = token.strip()
    token = token.rstrip("*")
    if token in ALLOWED:
        return 0
    if token in DENIED:
        return 3
    if token in REVIEW:
        return 1
    if token in {"UNKNOWN", "NOASSERTION", "NONE"}:
        return 2
    if token.startswith("SEE") or token.startswith("LicenseRef-"):
        return 1
    # Catch non-standard spellings such as "GPL-3.0+" or "AGPL".
    if re.match(r"^(A?GPL|SSPL|BUSL|CC-BY-NC)", token):
        return 3
    if re.match(r"^(LGPL|MPL|EPL|CDDL)", token):
        return 1
    # Unknown identifiers are treated as review-needed, not automatically safe.
    return 2


def parse(tokens):
    def parse_or(pos):
        value, pos = parse_and(pos)
        while pos < len(tokens) and tokens[pos] in ("OR",):
            pos += 1
            right, pos = parse_and(pos)
            # A dual license is usable if any branch is usable.
            value = min(value, right)
        return value, pos

    def parse_and(pos):
        value, pos = parse_atom(pos)
        while pos < len(tokens) and tokens[pos] in ("AND", "WITH"):
            pos += 1
            right, pos = parse_atom(pos)
            # Every component must be usable; the strictest component wins.
            value = max(value, right)
        return value, pos

    def parse_atom(pos):
        if pos >= len(tokens):
            return 2, pos
        token = tokens[pos]
        if token == "(":
            value, pos = parse_or(pos + 1)
            if pos < len(tokens) and tokens[pos] == ")":
                pos += 1
            return value, pos
        if token == ")":
            return parse_atom(pos + 1)
        return atom_value(token), pos + 1

    if not tokens:
        return 2
    value, _ = parse_or(0)
    return value


def classify(license_value):
    if isinstance(license_value, list):
        license_value = " OR ".join(str(item) for item in license_value)
    if isinstance(license_value, dict):
        license_value = license_value.get("type") or license_value.get("name") or ""
    expression = (license_value or "").strip()
    if not expression:
        return 2, "UNKNOWN"
    severity = parse(tokenize(expression))
    return severity, expression


try:
    data = json.load(sys.stdin)
except Exception as exc:  # pragma: no cover - defensive
    print(f"error: could not parse metadata for {label}: {exc}", file=sys.stderr)
    sys.exit(2)

packages = data.get("packages", [])
rows = []
first_party = 0
is_npm = data.get("kind") == "npm"
for package in packages:
    # Workspace members have no `source`; they are this project, not a
    # third-party dependency. Their own license is handled by the root LICENSE.
    # npm entries are all third-party after the lockfile root is skipped.
    if not is_npm and not package.get("source"):
        first_party += 1
        continue
    name = package.get("name") or "(unnamed)"
    version = package.get("version") or ""
    expression = package.get("license")
    severity, expression = classify(expression)
    rows.append((severity, name, version, expression))

rows.sort(key=lambda item: (item[0], item[1].lower(), item[2]))
counts = {0: 0, 1: 0, 2: 0, 3: 0}
for severity, *_ in rows:
    counts[severity] += 1

print(f"== {label} ==")
print(f"third-party packages: {len(rows)}")
if first_party:
    print(f"first-party workspace packages skipped: {first_party}")
for severity in (3, 1, 2):
    selected = [row for row in rows if row[0] == severity]
    if not selected:
        continue
    print(f"\n[{NAMES[severity]}] {len(selected)} package(s)")
    for _, name, version, expression in selected:
        print(f"  {name} {version} — {expression}")

if report_all:
    allowed = [row for row in rows if row[0] == 0]
    print(f"\n[ALLOW] {len(allowed)} package(s)")
    for _, name, version, expression in allowed:
        print(f"  {name} {version} — {expression}")
elif counts[0]:
    print(f"\n[ALLOW] {counts[0]} package(s) with permissive licenses (use LICENSE_REPORT_ALL=1 to list)")

print(
    f"\nSUMMARY {label} allowed={counts[0]} denied={counts[3]} "
    f"review={counts[1]} unknown={counts[2]} total={len(rows)}"
)
PY
)"

declare TOTALS_ALLOWED=0
declare TOTALS_DENIED=0
declare TOTALS_REVIEW=0
declare TOTALS_UNKNOWN=0
declare TOTALS_TOTAL=0
SCAN_OK=0
SCAN_ERRORS=0

parse_summary() {
  local file="$1"
  local line
  line="$(grep '^SUMMARY ' "$file" | tail -n 1 || true)"
  if [[ -z "$line" ]]; then
    return 1
  fi
  local allowed denied review unknown total
  allowed="$(sed -n 's/.* allowed=\([0-9]*\).*/\1/p' <<<"$line")"
  denied="$(sed -n 's/.* denied=\([0-9]*\).*/\1/p' <<<"$line")"
  review="$(sed -n 's/.* review=\([0-9]*\).*/\1/p' <<<"$line")"
  unknown="$(sed -n 's/.* unknown=\([0-9]*\).*/\1/p' <<<"$line")"
  total="$(sed -n 's/.* total=\([0-9]*\).*/\1/p' <<<"$line")"
  TOTALS_ALLOWED=$((TOTALS_ALLOWED + allowed))
  TOTALS_DENIED=$((TOTALS_DENIED + denied))
  TOTALS_REVIEW=$((TOTALS_REVIEW + review))
  TOTALS_UNKNOWN=$((TOTALS_UNKNOWN + unknown))
  TOTALS_TOTAL=$((TOTALS_TOTAL + total))
}

scan_cargo() {
  local label="$1"
  local manifest="$2"
  local json_file="$TMP_DIR/cargo-$(echo "$label" | tr ' /' '__').json"
  local report_file="$TMP_DIR/cargo-$(echo "$label" | tr ' /' '__').report"

  echo "Scanning $label..."
  if ! cargo metadata --format-version 1 --locked --manifest-path "$manifest" \
      >"$json_file" 2>"$TMP_DIR/cargo.err"; then
    echo "warning: cargo metadata failed for $label (skipping)" >&2
    sed -n '1,5p' "$TMP_DIR/cargo.err" >&2 || true
    SCAN_ERRORS=1
    return 1
  fi

  python3 -c "$PYTHON_SCAN" "$label" "$REPORT_ALL" <"$json_file" | tee "$report_file"
  parse_summary "$report_file" || return 1
  echo
}

scan_npm() {
  local lockfile="$1"
  local json_file="$TMP_DIR/npm.json"
  local report_file="$TMP_DIR/npm.report"

  if [[ ! -f "$lockfile" ]]; then
    echo "warning: $lockfile not found; skipping npm scan" >&2
    return 1
  fi
  if ! command -v node >/dev/null 2>&1; then
    echo "warning: node not found; skipping npm scan" >&2
    return 1
  fi

  echo "Scanning npm dependencies..."
  if ! node - "$lockfile" >"$json_file" 2>"$TMP_DIR/npm.err" <<'JS'
const fs = require("fs");
const path = require("path");

const lockfile = process.argv[2];
const lock = JSON.parse(fs.readFileSync(lockfile, "utf8"));
const packages = [];
const seen = new Set();

function addPackage(name, version, license, dev) {
  const key = `${name}@${version}`;
  if (seen.has(key)) {
    return;
  }
  seen.add(key);
  packages.push({ name, version: version || "", license: license || null, dev: Boolean(dev) });
}

for (const [key, value] of Object.entries(lock.packages || {})) {
  if (!key) {
    continue; // workspace root, private by definition
  }
  const name = key.replace(/^.*node_modules\//, "");
  if (!name || name.startsWith("node_modules/")) {
    continue;
  }
  let license = value.license;
  if (!license) {
    try {
      const packageFile = path.join(path.dirname(lockfile), key, "package.json");
      license = JSON.parse(fs.readFileSync(packageFile, "utf8")).license;
    } catch {
      license = null;
    }
  }
  addPackage(name, value.version, license, value.dev);
}

process.stdout.write(JSON.stringify({ kind: "npm", packages }));
JS
  then
    echo "warning: npm lockfile scan failed; skipping" >&2
    sed -n '1,5p' "$TMP_DIR/npm.err" >&2 || true
    return 1
  fi

  python3 -c "$PYTHON_SCAN" "npm (app/package-lock.json)" "$REPORT_ALL" \
    <"$json_file" | tee "$report_file"
  parse_summary "$report_file" || return 1
  echo
}

if scan_cargo "Cargo workspace" "Cargo.toml"; then SCAN_OK=1; fi
if scan_cargo "Tauri workspace" "app/src-tauri/Cargo.toml"; then SCAN_OK=1; fi
if scan_npm "app/package-lock.json"; then SCAN_OK=1; fi

if [[ "$SCAN_OK" -eq 0 ]]; then
  echo "error: no dependency source could be scanned" >&2
  exit 2
fi

if [[ "$SCAN_ERRORS" -ne 0 ]]; then
  echo "error: one or more dependency sources could not be scanned; fix the lockfile/metadata first." >&2
  exit 2
fi

echo "== Totals =="
echo "packages: $TOTALS_TOTAL | allowed: $TOTALS_ALLOWED | denied: $TOTALS_DENIED | review: $TOTALS_REVIEW | unknown: $TOTALS_UNKNOWN"
echo
echo "Policy: GPL/AGPL/SSPL/BUSL/NC/UNLICENSED are denied. MPL/LGPL/EPL/CDDL and"
echo "unrecognized identifiers require review. Dual licenses pass if any branch is"
echo "permissive (the project must elect that branch)."
echo

LEGAL_WARNINGS=0
if [[ ! -f LICENSE && ! -f LICENSE.md && ! -f LICENSE-MIT ]]; then
  echo "warning: no root LICENSE/LICENSE-MIT found; add project license texts before release." >&2
  LEGAL_WARNINGS=1
fi
if [[ ! -f LICENSE-APACHE && ! -f LICENSE-APACHE-2.0 ]]; then
  echo "warning: no LICENSE-APACHE found although the workspace declares Apache-2.0." >&2
  LEGAL_WARNINGS=1
fi
if [[ -f crates/player/assets/DejaVuSans.ttf ]] && \
   [[ ! -f docs/licenses/DejaVu.txt ]] && \
   ! compgen -G "crates/player/assets/*[Ll][Ii][Cc][Ee][Nn][Ss][Ee]*" >/dev/null; then
  echo "warning: DejaVuSans.ttf has no accompanying license text (expected docs/licenses/DejaVu.txt)." >&2
  LEGAL_WARNINGS=1
fi
for license_file in docs/licenses/SDL2.txt docs/licenses/OpenH264-BSD-2-Clause.txt docs/licenses/MPL-2.0.txt; do
  if [[ ! -f "$license_file" ]]; then
    echo "warning: $license_file is missing; collect it before packaging." >&2
    LEGAL_WARNINGS=1
  fi
done
if [[ ! -f docs/THIRD_PARTY_NOTICES.md ]]; then
  echo "warning: docs/THIRD_PARTY_NOTICES.md is missing." >&2
  LEGAL_WARNINGS=1
fi

if [[ "$TOTALS_DENIED" -gt 0 ]]; then
  echo "FAIL: $TOTALS_DENIED denied license(s) found." >&2
  exit 1
fi

if [[ "$STRICT" == "1" ]] && { [[ "$TOTALS_REVIEW" -gt 0 ]] || [[ "$TOTALS_UNKNOWN" -gt 0 ]]; }; then
  echo "FAIL (strict mode): $TOTALS_REVIEW review + $TOTALS_UNKNOWN unknown license(s)." >&2
  exit 1
fi

if [[ "$TOTALS_REVIEW" -gt 0 || "$TOTALS_UNKNOWN" -gt 0 || "$LEGAL_WARNINGS" -gt 0 ]]; then
  echo "PASS with warnings: no denied licenses, but review the items above."
  exit 0
fi

echo "PASS: no denied, review, or unknown licenses found."
