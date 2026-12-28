#!/usr/bin/env bash
# baribiz-rowcounts.sh — exact row count of every table in the public schema, one "table<TAB>rows" line
# per table, sorted by name in byte order (what LC_ALL=C join expects). Used by the restore drill and
# by hand to compare production and a restore:
#
#   baribiz-rowcounts.sh "$PROD_URL"    >prod.tsv
#   baribiz-rowcounts.sh "$RESTORE_URL" >restore.tsv
#   LC_ALL=C join -t $'\t' -a1 -a2 -e MISSING -o 0,1.2,2.2 prod.tsv restore.tsv
#
# The argument is a libpq connection string or URL. Read-only: it runs SELECT count(*) only.
# Install: install -m 0755 baribiz-rowcounts.sh /usr/local/bin/baribiz-rowcounts.sh
set -euo pipefail

conn="${1:?usage: baribiz-rowcounts.sh <postgres URL or conninfo>}"
q() { psql "$conn" -X -A -t -q -v ON_ERROR_STOP=1 -c "$1"; }

tables="$(q "SELECT quote_ident(tablename) FROM pg_tables WHERE schemaname = 'public' ORDER BY tablename COLLATE \"C\"")"
if [ -z "$tables" ]; then
  echo "rowcounts: no tables in schema public" >&2
  exit 1
fi
while read -r t; do
  [ -n "$t" ] || continue
  printf '%s\t%s\n' "$t" "$(q "SELECT count(*) FROM public.$t")"
done <<<"$tables"
