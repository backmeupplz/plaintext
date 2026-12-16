"""Adds a rendered CloudronManifest.json to CloudronVersions.json as a published version, which Cloudron installs from
and checks for updates (https://docs.cloudron.io/packaging/versions). A version already there is left as it was.
    python3 packaging/cloudron/versions.py out/cloudron/CloudronManifest.json store/CloudronVersions.json"""
import json, os, sys
from email.utils import formatdate

manifest_path, versions_path = sys.argv[1:]
manifest = json.load(open(manifest_path))
versions = json.load(open(versions_path)) if os.path.exists(versions_path) else {"stable": True, "versions": {}}
now = formatdate(usegmt=True)
versions["versions"].setdefault(manifest["version"], {"manifest": manifest, "creationDate": now, "ts": now, "publishState": "published"})
with open(versions_path, "w") as f:
    json.dump(versions, f, indent=2)
    f.write("\n")
