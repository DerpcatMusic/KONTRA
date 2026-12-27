# KONTRA roadmap

The roadmap and the feature status are one generated page: **[Progress](https://derpcatmusic.github.io/KONTRA/progress.html)**. It is rebuilt from source on every change to main by `website/build_site.py`, from the parity board (`tools/parity-board.py`) and the sound measurements in `website/progress.json`. Nothing on it is typed by hand, so it cannot go stale.

Sampler priorities, the only part decided by people:

| Sampler | Stage |
| --- | --- |
| Kontakt | In development |
| UVI / Falcon | In development |
| Opus / EastWest, HALion, HISE, other samplers | Next, in no fixed order |

To change a priority, edit this table and `NEXT` in `website/build_site.py` in the same PR.
