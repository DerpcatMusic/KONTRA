# KONTRA public site

Static HTML/CSS/JavaScript, published to GitHub Pages by `.github/workflows/pages.yml` on **every push to main**. The public pages need no browser API token.

Build and preview from the checked-out revision (choose an output directory on the dev drive):

```sh
python3 website/build_site.py /data/dev/workspace/RunScratch/kontra-site
python3 -m http.server 4173 --directory /data/dev/workspace/RunScratch/kontra-site
# open http://localhost:4173, Ctrl+C to stop
```

Three pages: Overview (`index.html`), Documentation (`docs.html`) and Progress (`progress.html`).

Progress is the one roadmap and compatibility page, and every number on it is generated. `build_site.py` fills its markers from the parity board (`tools/parity-board.py`, never committed): a rack strip per sampler with segmented meters per feature area, the sound-against-Kontakt scores from `progress.json`, and the full feature board with search and filters. Samplers without a reader yet are the `NEXT` list in `build_site.py`, which `ROADMAP.md` mirrors. The old `features.html`, `roadmap.html`, `parity.html` and `/tracker/` addresses redirect to Progress.

## Validation

```sh
python3 website/check.py
python3 website/test_build_site.py
node website/test-releases.cjs
python3 website/check.py /data/dev/workspace/RunScratch/kontra-site
```

Only public HTML, CSS, JavaScript, generated data and assets are deployed. Design context, checks and build scripts stay out of the artifact. Font and icon provenance/license files remain alongside assets.

The homepage queries GitHub's latest published release for its version/date and highlights the detected desktop platform. Direct downloads and release-history links work without JavaScript. API failure leaves the release-page link available. Update download asset names if release packaging changes.
