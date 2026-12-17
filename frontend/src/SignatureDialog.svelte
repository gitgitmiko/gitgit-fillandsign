<script>
  import SignaturePad from 'signature_pad';
  import { fileToSignature } from './removeBg.js';

  /** @type {{ loggedIn: boolean, onconfirm: (dataUrl: string) => Promise<void> | void }} */
  let { loggedIn, onconfirm } = $props();

  let dialog = $state();
  let canvas = $state();
  let fileInput = $state();
  let pad;
  let empty = $state(true);
  let color = $state('#111827');
  let busy = $state(false);
  let error = $state('');

  export function open() {
    error = '';
    dialog.showModal();
    // The canvas has no size while the dialog is closed, so size it (crisp on HiDPI) only once visible.
    const ratio = Math.max(window.devicePixelRatio || 1, 1);
    canvas.width = canvas.offsetWidth * ratio;
    canvas.height = canvas.offsetHeight * ratio;
    canvas.getContext('2d').scale(ratio, ratio);
    if (!pad) {
      pad = new SignaturePad(canvas, { minWidth: 0.8, maxWidth: 2.6 });
      pad.addEventListener('endStroke', () => (empty = pad.isEmpty()));
    }
    pad.penColor = color;
    clear();
  }

  function clear() {
    pad.clear();
    empty = true;
  }

  function undo() {
    const data = pad.toData();
    data.pop();
    pad.fromData(data);
    empty = pad.isEmpty();
  }

  function pickColor(c) {
    color = c;
    pad.penColor = c;
  }

  async function confirm(file) {
    busy = true;
    try {
      await onconfirm(file ? await fileToSignature(file) : pad.toDataURL('image/png'));
      dialog.close();
    } catch (e) {
      error = e.message;
    } finally {
      busy = false;
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby="sig-title">
  <h2 id="sig-title">Buat tanda tangan</h2>
  <p class="hint">
    Gambar dengan mouse, jari, atau stylus — atau unggah foto tanda tangan di kertas putih (latarnya otomatis dibuat transparan).
    {#if !loggedIn}Tanpa login, tanda tangan ini tidak disimpan dan hilang saat halaman ditutup.{/if}
  </p>

  <div class="pad">
    <canvas bind:this={canvas} aria-label="Area tanda tangan"></canvas>
    <div class="line"></div>
    {#if empty}<div class="placeholder">Tanda tangan di sini</div>{/if}
  </div>

  <div class="toolbar">
    <div class="colors" role="radiogroup" aria-label="Warna tinta">
      {#each [['#111827', 'Hitam'], ['#1d4ed8', 'Biru'], ['#b91c1c', 'Merah']] as [c, name]}
        <button class="swatch" class:active={color === c} style="background:{c}" aria-label={name} role="radio" aria-checked={color === c} onclick={() => pickColor(c)}></button>
      {/each}
    </div>
    <div class="actions">
      <button class="ghost" onclick={() => fileInput.click()} disabled={busy}>Unggah gambar</button>
      <input bind:this={fileInput} type="file" accept="image/*" hidden onchange={(e) => { const f = e.currentTarget.files[0]; e.currentTarget.value = ''; if (f) confirm(f); }} />
      <button class="ghost" onclick={undo} disabled={empty}>Urungkan</button>
      <button class="ghost" onclick={clear} disabled={empty}>Bersihkan</button>
    </div>
  </div>
  {#if error}<p class="msg error" role="alert">{error}</p>{/if}

  <div class="footer">
    <button class="ghost" onclick={() => dialog.close()}>Batal</button>
    <button class="primary" onclick={() => confirm()} disabled={empty || busy}>
      {busy ? 'Menyimpan…' : loggedIn ? 'Simpan & pakai' : 'Pakai'}
    </button>
  </div>
</dialog>

<style>
  dialog { width: min(720px, calc(100vw - 2rem)); border: none; border-radius: 16px; padding: 1.5rem; box-shadow: 0 20px 50px rgb(0 0 0 / 0.25); }
  dialog::backdrop { background: rgb(17 24 39 / 0.5); }
  .footer { display: flex; justify-content: flex-end; gap: 0.5rem; margin-top: 1.25rem; }
  .error { background: #fef2f2; color: var(--danger); }
</style>
