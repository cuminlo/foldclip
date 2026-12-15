# Hard module line-count limits and CI gates

Foldclip does not enforce a fixed line-count threshold for modules or implementation files, and will not add an automated CI gate based on file length. Splitting code is judged by responsibility, cohesion, and complexity instead.

## Why this is out of scope

A fixed threshold is arbitrary. Research found no authoritative language style guide or empirical result that establishes a magic number such as 600 lines as a file-size limit. Mainstream guidance recommends splitting by responsibility and keeping functions focused, while empirical studies warn that mechanically redistributing code into smaller files can be counterproductive.

Large files are not inherently defective. Well-regarded codebases contain large files with a clear role, and a hard line-count gate encourages line shuffling or arbitrary splits rather than better boundaries. Foldclip's standard therefore says to split a single implementation file when it accumulates orthogonal responsibilities or becomes difficult to navigate, review, or reason about; it deliberately sets no fixed target.

The full survey of style guides, linter defaults, empirical research, and large-file examples is in [`docs/research/module-size-limits.md`](../docs/research/module-size-limits.md).

## Prior requests

- #16: Add CI guardrail for the ~600-line module size limit
