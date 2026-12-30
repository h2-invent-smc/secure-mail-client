#!/usr/bin/env bash
# Startet einen Matrix-Server (Synapse) nur für Tests: ein leerer Ordner, nur
# auf diesem Rechner erreichbar, Geheimnisse zufällig bei jedem Start.
# Aufruf: start.sh <python mit Synapse> <leerer Ordner> <Port>, Pfade absolut.
set -euo pipefail
python="$1" dir="$2" port="$3"
mkdir -p "$dir"
# Synapse schreibt sein Protokoll in den aktuellen Ordner.
cd "$dir"
"$python" -m synapse.app.homeserver --generate-config --report-stats=no \
  --server-name smc.test --config-path "$dir/base.yaml" \
  --config-directory "$dir" --data-directory "$dir" >"$dir/setup.log" 2>&1
fast='{per_second: 1000, burst_count: 1000}'
cat >"$dir/test.yaml" <<YAML
listeners:
  - {port: $port, bind_addresses: [127.0.0.1], type: http, tls: false, resources: [{names: [client]}]}
# Kein anderer Server: Die Tests bleiben auf diesem Rechner.
federation_domain_whitelist: []
trusted_key_servers: []
enable_registration: true
enable_registration_without_verification: true
rc_login: {address: $fast, account: $fast, failed_attempts: $fast}
rc_registration: $fast
rc_message: $fast
room_list_publication_rules: [{action: allow}]
YAML
nohup "$python" -m synapse.app.homeserver -c "$dir/base.yaml" -c "$dir/test.yaml" \
  >"$dir/server.log" 2>&1 &
echo $! >"$dir/server.pid"
for _ in $(seq 60); do
  if curl -fsS --noproxy 127.0.0.1 "http://127.0.0.1:$port/_matrix/client/versions" >/dev/null 2>&1; then
    exit 0
  fi
  sleep 1
done
echo "Synapse antwortet nicht." >&2
tail -n 50 "$dir/server.log" >&2
exit 1
