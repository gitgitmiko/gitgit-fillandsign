<script>
  import { onMount, tick } from 'svelte';
  import PdfSigner from './PdfSigner.svelte';

  let googleBtn = $state();
  let user = $state(null);
  let clientId = $state('');
  let ads = $state(null); // { client, slot } when AdSense is configured
  let saved = $state([]); // signatures stored on the server (logged in only)
  let msg = $state('');

  async function api(path, opts = {}) {
    const res = await fetch(path, {
      ...opts,
      headers: opts.body ? { 'Content-Type': 'application/json' } : {},
    });
    if (!res.ok) throw new Error((await res.text()) || res.statusText);
    return res.status === 204 ? null : res.json();
  }

  function flash(text) {
    msg = text;
    setTimeout(() => (msg === text ? (msg = '') : null), 4000);
  }

  async function refresh() {
    const me = await api('/api/me');
    user = me.user;
    clientId = me.google_client_id;
    ads = me.ads;
    saved = user ? await api('/api/signatures') : [];
  }

  function loadGoogle() {
    if (!clientId) return;
    const init = () => {
      google.accounts.id.initialize({ client_id: clientId, callback: onGoogleLogin });
      if (!user && googleBtn) google.accounts.id.renderButton(googleBtn, { theme: 'outline', size: 'large', text: 'signin_with', shape: 'pill' });
    };
    if (window.google?.accounts) return init();
    const s = document.createElement('script');
    s.src = 'https://accounts.google.com/gsi/client';
    s.async = true;
    s.onload = init;
    document.head.appendChild(s);
  }

  async function onGoogleLogin({ credential }) {
    try {
      await api('/api/auth/google', { method: 'POST', body: JSON.stringify({ credential }) });
      await refresh();
      flash('Berhasil login. Tanda tangan yang Anda buat sekarang akan tersimpan.');
    } catch (e) {
      flash('Login gagal: ' + e.message);
    }
  }

  async function logout() {
    await api('/api/auth/logout', { method: 'POST' });
    window.google?.accounts.id.disableAutoSelect();
    await refresh();
    await tick();
    loadGoogle();
  }

  /** Saves a new signature; returns the stored entry so the signer can select it. */
  async function saveSig(dataUrl) {
    const { id } = await api('/api/signatures', { method: 'POST', body: JSON.stringify({ png: dataUrl }) });
    saved = await api('/api/signatures');
    return saved.find((s) => s.id === id);
  }

  async function deleteSig(id) {
    await api(`/api/signatures/${id}`, { method: 'DELETE' });
    saved = saved.filter((s) => s.id !== id);
  }

  onMount(() => {
    refresh().then(loadGoogle).catch((e) => flash('Server tidak bisa dihubungi: ' + e.message));
  });
</script>

<header>
  <div class="brand">✍️ <span>Fill &amp; Sign</span></div>
  {#if user}
    <div class="user">
      {#if user.picture}<img src={user.picture} alt="" referrerpolicy="no-referrer" />{/if}
      <span>{user.name ?? user.email}</span>
      <button class="ghost" onclick={logout}>Keluar</button>
    </div>
  {:else}
    <div bind:this={googleBtn}></div>
  {/if}
</header>

<main>
  {#if msg}<p class="msg" role="status">{msg}</p>{/if}
  <PdfSigner loggedIn={!!user} {ads} {saved} onsave={saveSig} ondelete={deleteSig} />
</main>

<footer>
  Dokumen PDF diproses di browser Anda dan tidak diunggah ke server. Tanda tangan tersimpan hanya bisa diakses akun Google Anda.
  · <a href="/privacy.html">Kebijakan Privasi</a>
</footer>
