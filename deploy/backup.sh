#!/bin/sh
# Daily backup of the Fill & Sign SQLite database to a separate disk.
# Run by deploy/fillandsign-backup.timer; safe while the app is running (VACUUM INTO snapshot).
set -eu
DEST=${BACKUP_DIR:-/mnt/data/backups/fillandsign}
KEEP_DAYS=${KEEP_DAYS:-30}
CONTAINER=${CONTAINER:-fillandsign-app-1}

# Refuse to write onto the system disk when the backup disk is not mounted.
case "$DEST" in /mnt/data/*) mountpoint -q /mnt/data || { echo "backup: /mnt/data is not mounted" >&2; exit 1; } ;; esac
mkdir -p "$DEST"

out="$DEST/fillandsign-$(date +%F).db"
docker exec "$CONTAINER" /fillandsign backup /data/backup-tmp.db >/dev/null
docker cp -q "$CONTAINER:/data/backup-tmp.db" "$out.part"
check=$(python3 -c 'import sqlite3,sys; print(sqlite3.connect(sys.argv[1]).execute("PRAGMA integrity_check").fetchone()[0])' "$out.part")
[ "$check" = ok ] || { echo "backup: integrity check failed: $check" >&2; rm -f "$out.part"; exit 1; }
mv "$out.part" "$out"
find "$DEST" -name 'fillandsign-*.db' -mtime +"$KEEP_DAYS" -delete
echo "backup: $out ($(du -h "$out" | cut -f1))"
