"""Rebuild the scalar spatiotemporal void-and-cluster masks for Tileink.

Only samples on the same time slice or temporal line interact (Wolfe et al.,
2021, 2022, A24 and A6 in docs/native/research-credits.md). Three
independent permutations avoid interpreting adjacent ranks as
coordinates of a vector. The low bits are dithered when sampling. This tool
needs NumPy, which is not a renderer or build dependency.
"""
from pathlib import Path
import numpy as np

SIZE = 32
N = SIZE**3


def mask(seed):
    rng = np.random.Generator(np.random.PCG64(seed))
    d = np.arange(SIZE)
    d = np.minimum(d, SIZE - d)
    kernel = np.exp(-0.5 * (d / 1.5)**2)
    xy = np.outer(kernel, kernel)
    # Pre-shift the toroidal kernels for the two interacting subspaces.
    plane = np.stack([np.roll(xy, (y, x), (0, 1)).ravel()
                      for y in range(SIZE) for x in range(SIZE)])
    line = np.stack([np.roll(kernel, t) for t in range(SIZE)])
    np.fill_diagonal(line, 0)
    scores = np.zeros((SIZE, SIZE**2), dtype=np.float64)
    active = np.zeros(N, dtype=bool)

    def update(index, add):
        t, p = divmod(index, SIZE**2)
        active[index] = add
        if add:
            scores[t] += plane[p]
            scores[:, p] += line[t]
        else:
            scores[t] -= plane[p]
            scores[:, p] -= line[t]

    def pick(cluster):
        return (np.argmax(np.where(active, scores.ravel(), -np.inf)) if cluster
                else np.argmin(np.where(active, np.inf, scores.ravel())))

    count = N // 10
    for i in rng.choice(N, count, replace=False):
        update(i, True)
    for _ in range(N):
        old = pick(True)
        update(old, False)
        new = pick(False)
        update(new, True)
        if old == new:
            break
    else:
        raise RuntimeError("prototype did not converge")
    prototype = active.copy(), scores.copy()
    ranks = np.empty(N, dtype=np.uint16)
    for rank in reversed(range(count)):
        i = pick(True)
        ranks[i] = rank
        update(i, False)
    active, scores = prototype
    for rank in range(count, N//2):
        i = pick(False)
        ranks[i] = rank
        update(i, True)
    # Invert the pattern. The full toroidal field has constant energy.
    active = ~active
    scores = plane[0].sum() + line[0].sum() - scores
    for rank in range(N//2, N):
        i = pick(True)
        ranks[i] = rank
        update(i, False)
    assert np.array_equal(np.sort(ranks), np.arange(N))
    return (ranks >> 7).astype(np.uint8)


if __name__ == "__main__":
    output = Path(__file__).resolve().parents[1] / "src/shaders/sampling/stbn.bin"
    output.parent.mkdir(exist_ok=True, parents=True)
    output.write_bytes(np.stack([mask(2026 + i) for i in range(3)], axis=1).tobytes())
