"""Assemble prebuilt local assets; no bundler, CDN or network request."""
from functools import lru_cache
import base64
import gzip
import json
from pathlib import Path


@lru_cache(maxsize=2)
def app_html(driver=False):
    root = Path(__file__).parent
    html = (root / "index.html").read_text()
    vendor = (root / "vendor/three.cjs").read_text()
    wrapped = "(function(){const module={exports:{}};(function(module,exports){\n" + vendor + "\n})(module,module.exports);window.THREE=module.exports;})();"
    encoded = base64.b64encode(gzip.compress(wrapped.encode(), mtime=0)).decode()
    # Inflate an unchanged prebuilt library in the browser, then execute it as an
    # inline script allowed by the host CSP. No eval, CDN, module URL or bundler.
    loader = "window.THREE_READY=(async()=>{const b=Uint8Array.from(atob('" + encoded + "'),c=>c.charCodeAt(0));const text=await new Response(new Blob([b]).stream().pipeThrough(new DecompressionStream('gzip'))).text();const s=document.createElement('script');s.textContent=text;document.head.append(s);return window.THREE;})().catch(()=>null);"
    script = (root / "app.js").read_text().replace("</script", "<\\/script")
    return html.replace("/*__STYLE__*/", (root / "style.css").read_text()).replace(
        "/*__VENDOR__*/", loader).replace(
        "/*__APP__*/", "window.FREIGHT_DRIVER=" + str(driver).lower() + ";\n" + script)


def offline_html(manifest):
    payload = json.dumps(manifest, ensure_ascii=True).replace("<", "\\u003c")
    document = '<script id="freight-offline-manifest" type="application/json">' + payload + '</script>'
    return app_html(driver=True).replace("</head>", document + "</head>")
