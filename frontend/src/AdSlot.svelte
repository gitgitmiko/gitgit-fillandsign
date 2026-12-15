<script>
  /** @type {{ client: string, slot: string }} */
  let { client, slot } = $props();

  $effect(() => {
    // Load the AdSense script lazily, only once, and only when an ad slot is actually on screen (landing page).
    if (!document.querySelector('script[data-adsense]')) {
      const s = document.createElement('script');
      s.src = `https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js?client=${encodeURIComponent(client)}`;
      s.async = true;
      s.crossOrigin = 'anonymous';
      s.dataset.adsense = '';
      document.head.appendChild(s);
    }
    try {
      (window.adsbygoogle = window.adsbygoogle || []).push({});
    } catch (e) {
      console.warn('adsense:', e);
    }
  });
</script>

<aside class="ad" aria-label="Iklan">
  <small>Iklan</small>
  <ins class="adsbygoogle" style="display:block" data-ad-client={client} data-ad-slot={slot} data-ad-format="auto" data-full-width-responsive="true"></ins>
</aside>

<style>
  /* AdSense marks a slot it could not fill; hide it rather than show an empty labelled box */
  .ad:has(:global(ins[data-ad-status='unfilled'])) { display: none; }
  .ad { margin-top: 1.5rem; padding-top: 1rem; border-top: 1px solid var(--border); min-height: 100px; }
  small { display: block; margin-bottom: 0.4rem; color: var(--muted); font-size: 0.7rem; text-transform: uppercase; letter-spacing: 0.06em; }
</style>
