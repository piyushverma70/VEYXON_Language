# VEYXON Package Registry (MVP)

Git-based index, no server: this directory is the registry. Serve it over
HTTPS (e.g. GitHub raw content) and point a project at it:

```toml
[registries.veyxon]
url = "https://raw.githubusercontent.com/piyushverma70/VEYXON_Language/main/registry"
require_signatures = false
```

Layout: official packages live in this repo's `registry/` folder. User
packages live in their own git repo: publish into a `registry/` folder there,
commit it, and users point `[registries.<name>] url` at that repo's raw
registry URL. Index entries carry a `repository` field pointing back to the
package's own git repo (`veyxon pkg publish --repository <git-url>`).

Publish: run `veyxon pkg publish --registry-dir registry` inside a package
directory, then commit the registry directory. Install verifies the SHA-256
checksum from `index/<name>.json` before extracting.

Honest limits: no hosted server, no accounts, unsigned entries
(`require_signatures = false`) until signing keys are set up. Public launch
needs registry Terms of Service and Privacy Policy first.

First publish: `cd examples/packages/hello_lib && veyxon pkg publish --registry-dir ../../../registry`, then commit `registry/` (index + tarball) with git.
