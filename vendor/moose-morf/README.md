# Vendored moose-morf (MORF v2)

Patched from Matari-Audio/MORF at `59abcb563584d70fc3091e39b9eee5c5b071e8d3`:
the GPU image atlas is 8192×8192 instead of 4096×4096 so large GGD
Modern & Massive artwork at large window sizes no longer overflows the
atlas and falls back to the slow CPU renderer.
