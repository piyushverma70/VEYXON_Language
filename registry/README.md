# VEYXON Package Registry (MVP)

Git-based index, no server: this directory is the registry. Serve it over
HTTPS (e.g. GitHub raw content) and point a project at it:

```toml
[registries.veyxon]
url = "https://raw.githubusercontent.com/piyushverma70/VEYXON_Language/main/registry"
require_signatures = false
```

Publish: run `veyxon pkg publish --registry-dir registry` inside a package
directory, then commit the registry directory. Install verifies the SHA-256
checksum from `index/<name>.json` before extracting.

Honest limits: no hosted server, no accounts, unsigned entries
(`require_signatures = false`) until signing keys are set up. Public launch
needs registry Terms of Service and Privacy Policy first.

First publish: `cd examples/packages/hello_lib && veyxon pkg publish --registry-dir ../../../registry`, then commit `registry/` (index + tarball) with git.
