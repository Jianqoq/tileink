# Renderer and game runtime review

Scope covers the changes from `267a3158` to `013f30d6`. The [previous comparison](../renderer-followup.md) is the starting point for the performance work.

## Standards

One confirmed correctness defect (P1), one open performance check and one follow-up measurement.

- Texture-only replacement used to validate the layer in isolation. A different mip limit can split a shared proxy. Both replacement paths now reserve space against the resulting set of distinct layers before publishing or mutating entities. The partition regression fills the material table, changes one of four placements and checks that rejection keeps the old table and entities.
- The previous mixed geometry and Vulkan GI results did not meet the performance requirement. Measure submit-to-completion time separately from GPU timestamps.
- Posed geometry bounds can scan the same vertices at multiple hierarchy levels. This needs a dense animation workload before choosing a different reduction. Inspection of the DX12 and Vulkan acceleration-structure barriers and resource retention did not identify a synchronization violation. Metal hardware remains untested.

## Spec

One confirmed behavior defect (P1), two incomplete targets and no unrelated feature additions identified.

- Converting arbitrary project settings to the nearest preset was lossy. Opening the graphics menu and changing only fog could enable cascades, shrink the atlas and round the streaming limit up. Preserve authored shadow settings and exact byte budgets when there is no matching preset. A round-trip test checks both device capability states.
- Two streaming thresholds prevent rapid toggling but cannot smooth the actual transition between unrelated world-cell models. Distinguish these transitions from the per-cluster geometric error bound.
- Repeat the mixed and indirect lighting comparisons using both graphics backends. The previous visual acceptance does not establish a performance gain.

## Dependency check

All 80 open Dependabot entries on the default branch referred to `website/package-lock.json`. An independent `npm audit --prefix website --package-lock-only --ignore-scripts --json` on this branch reported zero findings. A branch audit does not resolve the alerts on GitHub. Recheck the default branch after integration.
