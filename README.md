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

## Keamanan

- Login: ID token Google Identity Services diverifikasi di server (tanda tangan JWKS Google, `aud`, `iss`, `exp`, email terverifikasi).
- Sesi: cookie `__Host-sid` acak 256-bit, HttpOnly, Secure, SameSite=Strict. Di DB hanya disimpan hash SHA-256-nya. Berlaku 30 hari.
- Setiap query tanda tangan dibatasi ke `user_id` pemilik. Upload wajib PNG, divalidasi lewat magic bytes, ukurannya dibatasi.
- Header CSP, HSTS, nosniff, dan COOP. Container read-only, non-root, tanpa capability.

## Test

```sh
docker run --rm -v "$PWD/backend":/app -w /app rust:1-slim cargo test
```
