# Fill & Sign

Situs tanda tangan digital: `https://sign.gitgitdev.my.id`.

- Tanpa login: gambar → unduh PNG. Tidak ada yang disimpan.
- Login Google: tanda tangan disimpan di server (maks. 20 per akun, 300 KB per gambar).
- Alur: upload PDF → pilih ttd tersimpan atau buat baru (pop-up) → klik di halaman → geser/ubah ukuran → Ekspor PDF.
  PDF diproses di browser saja (pdf.js untuk tampilan, @cantoo/pdf-lib untuk menempel), tidak pernah diunggah ke server.

Stack: backend Rust (axum 0.8, SQLite), frontend Svelte 5 + Vite 8, satu container Docker.

## Jalankan

```sh
echo 'GOOGLE_CLIENT_ID=xxxx.apps.googleusercontent.com' > .env
docker compose -p fillandsign up -d --build   # → 127.0.0.1:8810
```

Iklan (opsional): isi `ADSENSE_CLIENT=ca-pub-…` dan `ADSENSE_SLOT=…` (ID unit iklan display) di `.env`, lalu jalankan ulang.
Iklan hanya tampil di halaman awal dan dilepas saat PDF dibuka; `/ads.txt` dan CSP untuk AdSense aktif otomatis.
Matikan *Auto ads* untuk situs ini di AdSense, karena Auto ads bisa menyisipkan iklan di halaman editor.

Database ada di volume Docker `fillandsign_data`. Tunnel: `~/.cloudflared/config.yml` (layanan `cloudflared-webunime`)
meneruskan `sign.gitgitdev.my.id` ke `127.0.0.1:8810`. DNS: CNAME `sign` → `<id-tunnel>.cfargotunnel.com` (proxied) di zona gitgitdev.my.id.

## Backup

`deploy/backup.sh` membuat snapshot database (`VACUUM INTO`, aman saat app berjalan), memeriksa integritasnya, lalu
menyimpannya di `/mnt/data/backups/fillandsign/fillandsign-YYYY-MM-DD.db` (HDD terpisah dari disk sistem; berhenti kalau
`/mnt/data` tidak ter-mount). Backup lebih lama dari 30 hari dihapus. Jadwal: setiap hari 02:17 lewat timer systemd user.

```sh
cp deploy/fillandsign-backup.{service,timer} ~/.config/systemd/user/
systemctl --user daemon-reload && systemctl --user enable --now fillandsign-backup.timer
```

Restore: hentikan app, salin backup ke volume sebagai `fillandsign.db`, lalu jalankan lagi:

```sh
docker compose -p fillandsign stop
docker run --rm -v fillandsign_data:/data -v /mnt/data/backups/fillandsign:/b alpine \
  sh -c 'cp /b/fillandsign-YYYY-MM-DD.db /data/fillandsign.db && rm -f /data/fillandsign.db-wal /data/fillandsign.db-shm && chown 65532:65532 /data/fillandsign.db'
docker compose -p fillandsign start
```

## Keamanan

- Login: ID token Google Identity Services diverifikasi di server (tanda tangan JWKS Google, `aud`, `iss`, `exp`, email terverifikasi).
- Sesi: cookie `__Host-sid` acak 256-bit, HttpOnly, Secure, SameSite=Strict. Di DB hanya disimpan hash SHA-256-nya. Berlaku 30 hari.
- Setiap query tanda tangan dibatasi ke `user_id` pemilik. Upload wajib PNG, divalidasi lewat magic bytes, ukurannya dibatasi.
- Header CSP, HSTS, nosniff, COOP, dan Permissions-Policy. Container read-only, non-root, tanpa capability.
- Rate limit: 30 request tulis (POST/DELETE) per menit per IP (`CF-Connecting-IP`), selebihnya 429.

## Test

```sh
docker run --rm -v "$PWD/backend":/app -w /app rust:1-slim cargo test
```
