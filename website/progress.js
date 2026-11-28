/* Open issues and releases come straight from GitHub, so this page is current without a rebuild. */
(function () {
  const api = 'https://api.github.com/repos/DerpcatMusic/KONTRA/';
  const get = path => fetch(api + path, {signal: AbortSignal.timeout(8000)}).then(r => r.ok ? r.json() : Promise.reject(r.status));
  const day = iso => new Date(iso).toLocaleDateString(undefined, {year: 'numeric', month: 'short', day: 'numeric'});
  const item = (title, url, note) => {
    if (!url.startsWith('https://github.com/DerpcatMusic/KONTRA/')) return null;
    const li = document.createElement('li'), a = document.createElement('a'), s = document.createElement('span');
    a.href = url; a.textContent = title; s.textContent = note;
    li.append(a, s);
    return li;
  };
  // The fallback link stays when GitHub cannot be reached or returns nothing.
  const fill = (id, items) => { items = items.filter(Boolean); if (items.length) document.getElementById(id).replaceChildren(...items); };
  get('issues?state=open&per_page=8').then(issues =>
    fill('issues', issues.filter(i => !i.pull_request).map(i => item(i.title, i.html_url, `#${i.number}`)))).catch(() => {});
  get('releases?per_page=6').then(releases =>
    fill('releases', releases.map(r => item(r.name || r.tag_name, r.html_url, day(r.published_at))))).catch(() => {});
})();
