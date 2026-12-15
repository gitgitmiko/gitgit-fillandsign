<script>
  import { tick } from 'svelte';
  import { getDocument, GlobalWorkerOptions } from 'pdfjs-dist';
  import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';
  import { PDFDocument, degrees } from '@cantoo/pdf-lib';
  import SignatureDialog from './SignatureDialog.svelte';
  import AdSlot from './AdSlot.svelte';

  GlobalWorkerOptions.workerSrc = workerUrl;

  /** @type {{ loggedIn: boolean, ads: { client: string, slot: string } | null, saved: { id: number, data_url: string }[], onsave: (url: string) => Promise<any>, ondelete: (id: number) => Promise<void> }} */
  let { loggedIn, ads, saved, onsave, ondelete } = $props();

  let drafts = $state([]); // guest signatures: memory only, gone when the page closes
  const signatures = $derived([...drafts, ...saved]);
  let dialog = $state();
  let dragOver = $state(false);

  let fileName = $state('');
  let bytes = null; // original PDF, never leaves the browser
  let pages = $state([]); // { ratio } per page
  let viewports = []; // pdf.js viewports at scale 1, used to map screen → PDF coordinates
  let canvases = $state([]);
  let placed = $state([]); // { id, page, fx, fy, fw, aspect, url }
  let selected = $state(null);
  let status = $state('');
  let busy = $state(false);

  const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);
  const heightFrac = (p) => (p.fw * pages[p.page].ratio) / p.aspect;

  function pick(e) {
    const file = e.currentTarget.files?.[0];
    e.currentTarget.value = '';
    if (file) open(file);
  }

  function drop(e) {
    e.preventDefault();
    dragOver = false;
    const file = e.dataTransfer.files?.[0];
    if (file) open(file);
  }

  async function open(file) {
    if (file.type && file.type !== 'application/pdf') {
      status = 'File harus berformat PDF.';
      return;
    }
    busy = true;
    status = 'Membuka dokumen…';
    try {
      bytes = new Uint8Array(await file.arrayBuffer());
      const doc = await getDocument({
        data: bytes.slice(), // pdf.js detaches the buffer it gets
        isEvalSupported: false,
        cMapUrl: '/pdfjs/cmaps/',
        standardFontDataUrl: '/pdfjs/standard_fonts/',
        wasmUrl: '/pdfjs/wasm/',
        iccUrl: '/pdfjs/iccs/',
      }).promise;
      const loaded = [];
      for (let i = 1; i <= doc.numPages; i++) loaded.push(await doc.getPage(i));
      viewports = loaded.map((p) => p.getViewport({ scale: 1 }));
      pages = viewports.map((v) => ({ ratio: v.width / v.height }));
      placed = [];
      fileName = file.name;
      await tick();
      for (let i = 0; i < loaded.length; i++) {
        status = `Menampilkan halaman ${i + 1} dari ${loaded.length}…`;
        const canvas = canvases[i];
        const scale = (canvas.parentElement.clientWidth * Math.min(window.devicePixelRatio || 1, 2)) / viewports[i].width;
        const viewport = loaded[i].getViewport({ scale });
        canvas.width = Math.floor(viewport.width);
        canvas.height = Math.floor(viewport.height);
        await loaded[i].render({ canvas, viewport }).promise;
      }
      if (signatures.length) {
        status = 'Seret tanda tangan ke halaman PDF (atau klik tanda tangan, lalu klik di halaman).';
      } else {
        status = 'Buat tanda tangan dulu.';
        dialog.open();
      }
    } catch (err) {
      console.error(err);
      pages = [];
      bytes = null;
      status = 'PDF tidak bisa dibuka: ' + (err.message ?? err);
    } finally {
      busy = false;
    }
  }

  /** Crops transparent margins so the placed signature hugs the ink. */
  async function trim(url) {
    const img = new Image();
    img.src = url;
    await img.decode();
    const c = document.createElement('canvas');
    c.width = img.naturalWidth;
    c.height = img.naturalHeight;
    const ctx = c.getContext('2d');
    ctx.drawImage(img, 0, 0);
    const { data, width, height } = ctx.getImageData(0, 0, c.width, c.height);
    let x0 = width, y0 = height, x1 = -1, y1 = -1;
    for (let y = 0; y < height; y++)
      for (let x = 0; x < width; x++)
        if (data[(y * width + x) * 4 + 3] > 0) {
          if (x < x0) x0 = x;
          if (x > x1) x1 = x;
          if (y < y0) y0 = y;
          if (y > y1) y1 = y;
        }
    if (x1 < 0) return { url, aspect: width / height };
    const pad = 4;
    x0 = Math.max(0, x0 - pad); y0 = Math.max(0, y0 - pad);
    x1 = Math.min(width - 1, x1 + pad); y1 = Math.min(height - 1, y1 + pad);
    const out = document.createElement('canvas');
    out.width = x1 - x0 + 1;
    out.height = y1 - y0 + 1;
    out.getContext('2d').drawImage(c, x0, y0, out.width, out.height, 0, 0, out.width, out.height);
    return { url: out.toDataURL('image/png'), aspect: out.width / out.height };
  }

  async function created(dataUrl) {
    const sig = loggedIn ? await onsave(dataUrl) : { id: crypto.randomUUID(), data_url: dataUrl, label: 'Sementara' };
    if (!loggedIn) drafts.push(sig);
    selected = sig;
    status = 'Seret tanda tangan ke halaman, atau klik di halaman untuk menempelkannya.';
  }

  async function removeSig(s) {
    if (!confirm(loggedIn && !s.label ? 'Hapus tanda tangan tersimpan ini?' : 'Hapus tanda tangan ini?')) return;
    if (s.label) drafts = drafts.filter((d) => d.id !== s.id);
    else await ondelete(s.id);
    if (selected?.id === s.id) selected = null;
  }

  const FW = 0.25; // default signature width, as a fraction of the page width

  /** Places `sig` centred on (x, y) in viewport coordinates of the page element. */
  async function placeAt(pageEl, x, y, sig) {
    const page = Number(pageEl.dataset.page);
    const rect = pageEl.getBoundingClientRect();
    const { url, aspect } = await trim(sig.data_url);
    const p = { id: crypto.randomUUID(), page, fw: FW, aspect, url, fx: 0, fy: 0 };
    p.fx = clamp((x - rect.left) / rect.width - FW / 2, 0, 1 - FW);
    p.fy = clamp((y - rect.top) / rect.height - heightFrac(p) / 2, 0, Math.max(0, 1 - heightFrac(p)));
    placed.push(p);
    selected = null;
    status = 'Geser untuk memindahkan, tarik sudut kanan bawah untuk mengubah ukuran.';
  }

  function place(e) {
    if (selected) placeAt(e.currentTarget, e.clientX, e.clientY, selected);
  }

  let ghost = $state(null); // { url, x, y, w, h } preview that follows the pointer while dragging from the picker
  let hoverPage = $state(-1);
  const pageUnder = (x, y) => document.elementsFromPoint(x, y).find((el) => el.classList.contains('page'));

  /** Drag a signature from the picker onto a page; a plain click still just selects it. */
  function dragFromPicker(e, sig) {
    if (e.button !== 0) return;
    const sx = e.clientX, sy = e.clientY;
    let dragging = false;
    let shape = { url: sig.data_url, aspect: 3 };
    trim(sig.data_url).then((t) => (shape = t));
    const move = (ev) => {
      if (!dragging && Math.hypot(ev.clientX - sx, ev.clientY - sy) < 6) return;
      dragging = true;
      ev.preventDefault();
      const el = pageUnder(ev.clientX, ev.clientY);
      const w = (el ?? document.querySelector('.page')).clientWidth * FW;
      ghost = { url: shape.url, x: ev.clientX, y: ev.clientY, w, h: w / shape.aspect };
      hoverPage = el ? Number(el.dataset.page) : -1;
      // Let the user reach pages below the fold (touch screens cannot scroll mid-drag).
      if (ev.clientY > innerHeight - 60) scrollBy(0, 18);
      else if (ev.clientY < 60) scrollBy(0, -18);
    };
    const end = (ev) => {
      removeEventListener('pointermove', move);
      removeEventListener('pointerup', end);
      removeEventListener('pointercancel', end);
      ghost = null;
      hoverPage = -1;
      if (!dragging || ev.type === 'pointercancel') return;
      const el = pageUnder(ev.clientX, ev.clientY);
      if (el) placeAt(el, ev.clientX, ev.clientY, sig);
      else status = 'Lepaskan tanda tangan di atas halaman PDF.';
    };
    addEventListener('pointermove', move, { passive: false });
    addEventListener('pointerup', end);
    addEventListener('pointercancel', end);
  }

  function drag(e, p, mode) {
    e.stopPropagation();
    e.preventDefault();
    const rect = e.currentTarget.closest('.page').getBoundingClientRect();
    const s = { x: e.clientX, y: e.clientY, fx: p.fx, fy: p.fy, fw: p.fw };
    const move = (ev) => {
      const dx = (ev.clientX - s.x) / rect.width;
      const dy = (ev.clientY - s.y) / rect.height;
      if (mode === 'move') {
        p.fx = clamp(s.fx + dx, 0, 1 - p.fw);
        p.fy = clamp(s.fy + dy, 0, Math.max(0, 1 - heightFrac(p)));
      } else {
        const maxW = Math.min(1 - p.fx, ((1 - p.fy) * p.aspect) / pages[p.page].ratio);
        p.fw = clamp(s.fw + dx, 0.04, maxW);
      }
    };
    window.addEventListener('pointermove', move);
    window.addEventListener('pointerup', () => window.removeEventListener('pointermove', move), { once: true });
  }

  async function exportPdf() {
    busy = true;
    status = 'Membuat PDF…';
    try {
      const doc = await PDFDocument.load(bytes);
      const docPages = doc.getPages();
      const images = new Map();
      for (const p of placed) {
        if (!images.has(p.url)) images.set(p.url, await doc.embedPng(p.url));
        const vp = viewports[p.page];
        const w = p.fw * vp.width;
        const h = w / p.aspect;
        // The image's bottom-left corner as seen on screen, mapped into PDF space (handles crop box and page rotation).
        const [x, y] = vp.convertToPdfPoint(p.fx * vp.width, p.fy * vp.height + h);
        docPages[p.page].drawImage(images.get(p.url), { x, y, width: w, height: h, rotate: degrees(vp.rotation) });
      }
      const out = await doc.save();
      const a = document.createElement('a');
      a.href = URL.createObjectURL(new Blob([out], { type: 'application/pdf' }));
      a.download = fileName.replace(/\.pdf$/i, '') + '-ditandatangani.pdf';
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 10_000);
      status = 'PDF berhasil diekspor.';
    } catch (err) {
      console.error(err);
      status = 'Gagal ekspor: ' + (err.message ?? err);
    } finally {
      busy = false;
    }
  }
</script>

<SignatureDialog bind:this={dialog} {loggedIn} onconfirm={created} />

{#if !pages.length}
  <section class="card intro">
    <h1>Tanda tangani dokumen PDF online, gratis</h1>
    <ol class="steps">
      <li><b>Upload</b> dokumen PDF</li>
      <li><b>{loggedIn ? 'Pilih' : 'Buat'}</b> tanda tangan{loggedIn ? ' tersimpan atau buat baru' : ''}</li>
      <li><b>Tempel</b> di halaman, atur posisi &amp; ukuran</li>
      <li><b>Ekspor</b> PDF yang sudah ditandatangani</li>
    </ol>
    <label class="drop" class:over={dragOver} ondragover={(e) => { e.preventDefault(); dragOver = true; }} ondragleave={() => (dragOver = false)} ondrop={drop}>
      <input type="file" accept="application/pdf,.pdf" onchange={pick} disabled={busy} />
      <span class="big">📄</span>
      <span><b>{busy ? 'Membuka…' : 'Pilih file PDF'}</b> atau seret ke sini</span>
      <small>Dokumen diproses di browser Anda dan tidak diunggah ke server.</small>
    </label>
    {#if status}<p class="msg" role="status">{status}</p>{/if}
    {#if !loggedIn}
      <p class="hint tip">Login dengan Google (kanan atas) agar tanda tangan tersimpan dan bisa dipakai lagi. Tanpa login, Anda perlu membuat tanda tangan setiap kali.</p>
    {/if}
    <!-- Ads live only on this landing card: it unmounts as soon as a PDF is opened. -->
    {#if ads}<AdSlot client={ads.client} slot={ads.slot} />{/if}
  </section>

  <section class="card faq">
    <h2>Pertanyaan umum</h2>
    <details><summary>Apakah dokumen saya diunggah ke server?</summary><p>Tidak. PDF dibuka dan ditandatangani di perangkat Anda sendiri, lalu langsung diunduh ke perangkat Anda.</p></details>
    <details><summary>Apakah perlu login?</summary><p>Tidak wajib. Login dengan Google hanya diperlukan jika Anda ingin menyimpan tanda tangan untuk dipakai lagi.</p></details>
    <details><summary>Apakah gratis?</summary><p>Ya, gratis dan tanpa instal aplikasi. Bisa dipakai di HP maupun komputer.</p></details>
    <details><summary>Apakah PDF hasilnya bisa dibuka di aplikasi lain?</summary><p>Bisa. Hasilnya PDF standar dengan tanda tangan sebagai gambar, bisa dibuka di Adobe Reader, browser, atau aplikasi PDF lain.</p></details>
  </section>
{:else}
  <section class="card bar">
    <div class="doc">
      <span class="name" title={fileName}>📄 {fileName} · {pages.length} hal.</span>
      <label class="ghost file">Ganti PDF<input type="file" accept="application/pdf,.pdf" onchange={pick} disabled={busy} /></label>
      <button class="primary" onclick={exportPdf} disabled={busy || placed.length === 0}>Ekspor PDF</button>
    </div>
    <div class="picker">
      {#each signatures as s (s.id)}
        <div class="sig" class:active={selected?.id === s.id}>
          <button class="pick" onpointerdown={(e) => dragFromPicker(e, s)} onclick={() => (selected = selected?.id === s.id ? null : s)} aria-pressed={selected?.id === s.id} title="Seret ke halaman, atau klik lalu klik di halaman">
            <img src={s.data_url} alt="Tanda tangan" draggable="false" />
            {#if s.label}<small>{s.label}</small>{/if}
          </button>
          <button class="del" aria-label="Hapus tanda tangan" onclick={() => removeSig(s)}>×</button>
        </div>
      {/each}
      <button class="ghost new" onclick={() => dialog.open()}>＋ Buat tanda tangan</button>
    </div>
    {#if status}<p class="msg" role="status">{status}</p>{/if}
  </section>
{/if}

<div class="pages" class:placing={selected}>
  {#each pages as pg, i}
    <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
    <div class="page" class:drop-target={hoverPage === i} data-page={i} style="aspect-ratio:{pg.ratio}" onclick={place}>
      <canvas bind:this={canvases[i]}></canvas>
      {#each placed.filter((p) => p.page === i) as p (p.id)}
        <div class="placed" style="left:{p.fx * 100}%; top:{p.fy * 100}%; width:{p.fw * 100}%; aspect-ratio:{p.aspect}" onpointerdown={(e) => drag(e, p, 'move')} onclick={(e) => e.stopPropagation()}>
          <img src={p.url} alt="Tanda tangan" draggable="false" />
          <button class="remove" aria-label="Hapus dari halaman" onpointerdown={(e) => e.stopPropagation()} onclick={() => (placed = placed.filter((q) => q.id !== p.id))}>×</button>
          <span class="resize" onpointerdown={(e) => drag(e, p, 'resize')}></span>
        </div>
      {/each}
      <span class="pageno">{i + 1}</span>
    </div>
  {/each}
</div>

{#if ghost}
  <img class="drag-preview" src={ghost.url} alt="" style="left:{ghost.x - ghost.w / 2}px; top:{ghost.y - ghost.h / 2}px; width:{ghost.w}px; height:{ghost.h}px" />
{/if}

<style>
  .intro h1 { margin-bottom: 1rem; }
  .faq h2 { margin-bottom: 0.75rem; }
  .faq details { border-top: 1px solid var(--border); padding: 0.7rem 0; }
  .faq summary { cursor: pointer; font-weight: 600; }
  .faq p { margin: 0.5rem 0 0; color: var(--muted); line-height: 1.55; }
  .steps { display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: 0.6rem; padding: 0; margin: 0 0 1.25rem; list-style: none; counter-reset: s; }
  .steps li { counter-increment: s; background: #f9fafb; border: 1px solid var(--border); border-radius: 12px; padding: 0.7rem 0.8rem; font-size: 0.92rem; }
  .steps li::before { content: counter(s); display: inline-grid; place-items: center; width: 22px; height: 22px; margin-right: 0.45rem; border-radius: 50%; background: var(--primary); color: #fff; font-size: 0.8rem; font-weight: 700; }
  .drop { position: relative; display: grid; place-items: center; gap: 0.4rem; padding: 2.5rem 1rem; border: 2px dashed #c7d2fe; border-radius: 14px; background: #f8faff; text-align: center; cursor: pointer; }
  .drop.over, .drop:hover { border-color: var(--primary); background: #eef2ff; }
  .drop:focus-within { outline: 2px solid var(--primary); outline-offset: 2px; }
  .drop input, .file input { position: absolute; inset: 0; opacity: 0; cursor: pointer; }
  .drop .big { font-size: 2.5rem; }
  .drop small { color: var(--muted); }
  .tip { margin: 1rem 0 0; font-size: 0.9rem; }
  .bar { position: sticky; top: 0.5rem; z-index: 5; padding: 1rem; }
  .doc { display: flex; flex-wrap: wrap; align-items: center; gap: 0.5rem; }
  .name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-weight: 600; }
  .file { position: relative; display: inline-block; border: 1px solid var(--border); border-radius: 10px; padding: 0.5rem 1rem; cursor: pointer; }
  .file:focus-within { outline: 2px solid var(--primary); outline-offset: 2px; }
  .picker { display: flex; gap: 0.6rem; overflow-x: auto; padding: 0.9rem 0.2rem 0.3rem; align-items: stretch; }
  .sig { position: relative; flex: none; width: 140px; border: 2px solid var(--border); border-radius: 10px; background: #fff; }
  .sig.active { border-color: var(--primary); box-shadow: 0 0 0 3px #e0e7ff; }
  .pick { display: grid; gap: 0.1rem; width: 100%; padding: 0.3rem; background: none; cursor: grab; touch-action: pan-x; user-select: none; -webkit-user-select: none; }
  .pick img { -webkit-user-drag: none; }
  .drag-preview { position: fixed; z-index: 50; pointer-events: none; opacity: 0.75; outline: 1px dashed var(--primary); background: rgb(238 242 255 / 0.35); filter: drop-shadow(0 4px 8px rgb(0 0 0 / 0.2)); }
  .page.drop-target { outline: 3px solid #a5b4fc; }
  .pick img { width: 100%; aspect-ratio: 3 / 1; object-fit: contain; }
  .pick small { color: var(--muted); font-size: 0.72rem; }
  .del { position: absolute; top: -9px; right: -9px; width: 22px; height: 22px; padding: 0; border-radius: 50%; background: #fff; border: 1px solid var(--border); color: var(--danger); line-height: 1; }
  .new { flex: none; white-space: nowrap; border-style: dashed; }
  .pages { display: grid; grid-template-columns: minmax(0, 1fr); gap: 1rem; margin-top: 1rem; }
  .page { position: relative; background: #fff; box-shadow: 0 1px 6px rgb(0 0 0 / 0.15); overflow: hidden; }
  .placing .page { cursor: copy; }
  :global(body:has(.drag-preview)) { cursor: grabbing; user-select: none; }
  .page canvas { display: block; width: 100%; height: 100%; }
  .pageno { position: absolute; right: 6px; bottom: 4px; font-size: 0.75rem; color: var(--muted); pointer-events: none; }
  .placed { position: absolute; outline: 1px dashed var(--primary); cursor: move; touch-action: none; }
  .placed img { display: block; width: 100%; height: 100%; pointer-events: none; user-select: none; }
  .remove { position: absolute; top: -12px; right: -12px; width: 24px; height: 24px; padding: 0; border-radius: 50%; background: var(--danger); color: #fff; line-height: 1; }
  .resize { position: absolute; right: -7px; bottom: -7px; width: 14px; height: 14px; background: var(--primary); border: 2px solid #fff; border-radius: 3px; cursor: nwse-resize; touch-action: none; }
</style>
