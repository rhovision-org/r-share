#!/usr/bin/env bash
# Draft-only ordinary safe-profile qualification on the exact qualified rail.
# No public endpoints, real funds, experimental cover or audit-reproduction lane.
set -euo pipefail
# Progress metadata only; never emit arguments, payloads or child output.
qualification_stage() {
  printf 'qualification-stage: %s %s at %s\n' "$1" "$2" "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
}
qualification_stage started isolated-setup
app="$(realpath "$1")"
rail="$(realpath "$2")"
rnode="$(realpath "$3")"
group="${4:-all}"
if [[ "$group" != clients && "$group" != all ]]; then
  suites=$("$app/.venv/bin/python" "$app/tools/current_safe_groups.py" "$group")
  test -n "$suites"
fi
test "$(git -C "$rail" rev-parse HEAD)" = 9bcc2121d438bb205e3d44a0fc3e45a2bac22cf1
echo "7c11b0bc8115936120c70489d4bfc0d4f319d0c776ed5e4616335a42016e848c  $rnode" | sha256sum -c -
test "$(ip -o link show | wc -l)" -eq 1
test -z "$(ip route show default)"
cd "$rail"
test ! -e .devnet
export RCASH_NET=devnet RCASH_REMOTE=1 RCASH_NODE=http://127.0.0.1:40403 RCASH_SHARD=/root
export RCASH_DEPLOY_TIMEOUT=120 RCASH_FINALITY_TIMEOUT=120 RCASH_REQUIRE_VERIFIED_RECEIPT=1
unset RCASH_SIGNING RCASH_GENESIS RCASH_NETWORK_ID
export CARGO_NET_OFFLINE=true CI=true
umask 077
mkdir -p .devnet/genesis
names="$(cd "$app" && .venv/bin/python tools/check_faucet_receipts.py --names)"
# All existing named ordinary actors are pre-funded in the disposable genesis,
# using the qualified native lane's genesis funding mechanism, not fake faucet receipts.
export RSHARE_EXPECTED_NAMES="$names"
.venv/bin/python tools/keygen.py --out .devnet/keys.json --names "$names,key12,key13,key14,key15,key16,key17,key18,key19,key20,key21,key22" --count 0
# Public throwaway devnet-only deployer already defined by the R-Cash keygen.
.venv/bin/python - <<'PY'
from pathlib import Path
import json, os
from tools.keygen import DEPLOYER_KEY, DEPLOYER_ADDR, public_key
genesis = Path(".devnet/genesis")
(genesis / "validator.key").write_text(DEPLOYER_KEY + "\n")
(genesis / "bonds.txt").write_text(public_key(DEPLOYER_KEY).hex() + " 100\n")
keys = json.loads(Path(".devnet/keys.json").read_text())
assert all(f"key{i}" in keys for i in range(12, 23))
assert set(os.environ["RSHARE_EXPECTED_NAMES"].split(",")) <= keys.keys()
assert keys["deployer"]["address"] == DEPLOYER_ADDR
(genesis / "wallets.txt").write_text("".join(k["address"] + ",1000000000000\n" for k in keys.values()))
PY
"$rnode" run -s --dev-mode --autopropose --no-upnp --host 127.0.0.1 --api-host 127.0.0.1 --api-port-admin-http 40405             --data-dir "$PWD/.devnet/node"             --bonds-file "$PWD/.devnet/genesis/bonds.txt"             --wallets-file "$PWD/.devnet/genesis/wallets.txt"             --validator-private-key-path "$PWD/.devnet/genesis/validator.key"             --deployer-private-key "$(cat .devnet/genesis/validator.key)" > .devnet/node.log 2>&1 &
pid=$!
trap 'kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true' EXIT
for i in $(seq 1 90); do
  kill -0 "$pid"
  if curl -fsS "$RCASH_NODE/api/blocks/0/0" | jq -e 'any(.[]; .blockNumber == 0 and (.blockHash | length) == 64)' >/dev/null; then break; fi
  sleep 2
done
curl -fsS "$RCASH_NODE/api/blocks/0/0" | jq -e 'any(.[]; .blockNumber == 0 and (.blockHash | length) == 64)'
export RCASH_GENESIS=$(curl -fsS "$RCASH_NODE/api/blocks/0/0" | jq -er 'map(select(.blockNumber == 0))[0].blockHash')
export RCASH_NETWORK_ID=$(curl -fsS "$RCASH_NODE/api/v1/status" | jq -er 'select(.shardId == "/root") | .networkId | select(length > 0)')
jq -n --arg group "$group" --arg app "$(git -C "$app" rev-parse HEAD)" \
  --arg rail "$(git -C "$rail" rev-parse HEAD)" --arg genesis "$RCASH_GENESIS" \
  --arg network "$RCASH_NETWORK_ID" --arg shard "$RCASH_SHARD" \
  '{group:$group, app:$app, rail:$rail, genesis:$genesis, network:$network, shard:$shard}' \
  > "$app/deployments/current-devnet.json"
qualification_stage completed isolated-setup
qualification_stage started rail-install
.venv/bin/python harness/install_testnet.py --node "$RCASH_NODE" --keys .devnet/keys.json             --admin-keys .devnet/keys.json --ops .devnet/ops --state .devnet/v3-install.json             --manifest deployments/devnet-v4.json --min-lock-blocks 10 --fresh
jq -e '.steps | .["51_lock"] as $lock | .["51_pool"] as $pool |
  ($lock.deploy_id | type == "string" and length > 0) and
  ($pool.deploy_id | type == "string" and length > 0) and
  ($lock.block | type == "string" and length == 64) and
  ($pool.block | type == "string" and length == 64) and
  ($lock.uris | length > 0 and all(.[]; type == "string" and startswith("rho:id:"))) and
  ($pool.uris | length > 0 and all(.[]; type == "string" and startswith("rho:id:")))' .devnet/v3-install.json

qualification_stage completed rail-install

cd "$app"
export RCASH_DIR="$rail" RSHARE_CURRENT_RAIL=1
export RSHARE_NODE="$RCASH_NODE" RSHARE_SHARD="$RCASH_SHARD" RSHARE_ADMIN=http://127.0.0.1:40405
qualification_stage started app-install
make keys install
qualification_stage completed app-install
if [[ "$group" != clients ]]; then
  qualification_stage started ordinary-suites
  if [[ "$group" == all ]]; then
    make unit-all
    suites=$(.venv/bin/python -c 'from harness.run_suites import DEFAULT; print(",".join(DEFAULT))')
  else
    .venv/bin/python harness/run_suites.py --suites "$suites"
  fi
  jq -e --arg suites "$suites" '
    .profile == "safe" and .experimental == false and
    ([.results[].suite] == ($suites | split(","))) and
    all(.results[]; .status == "pass" and .returncode == 0)
  ' deployments/suite-results.json
  qualification_stage completed ordinary-suites
  if [[ "$group" != all ]]; then exit 0; fi
fi
qualification_stage started cli-journey
make client-journey
qualification_stage completed cli-journey
qualification_stage started browser-preparation
.venv/bin/python tools/browser_fixtures.py
npm --prefix web run build
npm --prefix web run typecheck:e2e
make client-keystores
qualification_stage completed browser-preparation
qualification_stage started browser-journeys
(cd web && npx playwright test --reporter=json > ../deployments/current-browser-results.json)
jq -e '.stats.expected > 0 and .stats.unexpected == 0 and .stats.skipped == 0 and .stats.flaky == 0' \
  deployments/current-browser-results.json
qualification_stage completed browser-journeys
