"""Headless Chrome against real FastAPI via request interception; no dev server.

Run from the project root with the dev dependencies installed. All data and tokens
are synthetic. Screenshots are evidence of the web resource, not native app runs.
"""
import asyncio
import json
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from fastapi.testclient import TestClient
from playwright.async_api import async_playwright, expect
from freight.api import create_app
from freight.cache import Cache
from freight.contracts import SourcePolicy
from freight.service import FreightService


async def main():
    screenshots = ROOT / "docs/screenshots"
    screenshots.mkdir(exist_ok=True)
    errors = []
    token = "synthetic-browser-test-" + "x" * 40
    with tempfile.TemporaryDirectory() as directory:
        cache = Cache(Path(directory) / "test.sqlite", [SourcePolicy(source="synthetic", methods=["fixture"],
            authorization_reference="synthetic browser acceptance", model_processing_permitted=True,
            export_permitted=True, polling_permitted=True, query_budget_per_hour=6)])
        service = FreightService(cache)
        try:
            with TestClient(create_app(cache, token, service)) as client:
                async with async_playwright() as playwright:
                    browser = await playwright.chromium.launch(headless=True,
                        executable_path="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                        args=["--disable-features=MacAppCodeSignClone", "--use-angle=swiftshader", "--enable-unsafe-swiftshader"])
                    async def intercept(route):
                        request = route.request
                        response = await asyncio.to_thread(client.request, request.method,
                            request.url.replace("http://testserver", ""), content=request.post_data_buffer,
                            headers=dict(request.headers))
                        headers = {k: v for k, v in response.headers.items() if k not in ("content-length", "content-encoding", "transfer-encoding")}
                        await route.fulfill(status=response.status_code, headers=headers, body=response.content)

                    async def connect(page):
                        page.on("pageerror", lambda error: errors.append(str(error)))
                        await page.route("http://testserver/**", intercept)
                        await page.goto("http://testserver/")
                        await page.get_by_label("Local access token", exact=True).fill(token)
                        await page.get_by_role("button", name="Connect", exact=True).click()
                        await expect(page.locator("#app")).to_be_visible()

                    context = await browser.new_context(viewport={"width": 1365, "height": 1000}, accept_downloads=True)
                    page = await context.new_page()
                    await connect(page)
                    await page.get_by_role("button", name="Load synthetic journey", exact=True).click()
                    await page.locator("#offers tr").filter(has_text="journey-0").wait_for()
                    await page.get_by_role("button", name="Optimize journey", exact=True).click()
                    await page.locator("[data-inspect]").first.wait_for(timeout=45000)
                    await page.locator("#twin canvas").wait_for()
                    await page.locator("#stop-slider").focus()
                    await page.keyboard.press("ArrowRight")
                    await expect(page.locator("#cargo-list")).to_contain_text("pallet-")
                    await page.screenshot(path=str(screenshots / "dispatch-wide.png"), full_page=True)
                    assert await page.locator("#twin canvas").count() == 1
                    overflow = await page.evaluate("document.documentElement.scrollWidth > innerWidth")
                    assert not overflow, "wide layout overflows horizontally"
                    # Exercise actual explicit review dialog and versioned server mutation.
                    await page.get_by_role("button", name="Review plan", exact=True).click()
                    await page.locator("#dialog-input").fill("Operator reviewed synthetic source terms and cargo checks")
                    await page.locator("#dialog-form").get_by_role("button", name="Save", exact=True).click()
                    await expect(page.locator("#notice")).to_contain_text("Sandbox plan reviewed")
                    async with page.expect_download() as information:
                        await page.get_by_role("button", name="Export driver manifest", exact=True).click()
                    download = await information.value
                    manifest_path = Path(directory) / "manifest.json"
                    await download.save_as(str(manifest_path))
                    manifest = json.loads(manifest_path.read_text())
                    assert manifest["version"] == 2 and manifest["executable"] is False
                    await page.locator("#journey").screenshot(path=str(screenshots / "cargo-wide.png"))
                    async with page.expect_download() as information:
                        await page.get_by_role("button", name="Save offline driver app", exact=True).click()
                    bundle = await information.value
                    bundle_path = Path(directory) / "driver.html"
                    await bundle.save_as(str(bundle_path))
                    assert token not in bundle_path.read_text(), "private operator token leaked into export"
                    mobile = await browser.new_context(viewport={"width": 393, "height": 852}, is_mobile=True,
                                                       device_scale_factor=2, has_touch=True)
                    phone = await mobile.new_page()
                    await connect(phone)
                    await phone.get_by_role("button", name="Driver view", exact=True).click()
                    await phone.locator("#journey").scroll_into_view_if_needed()
                    await phone.locator("#twin canvas").wait_for()
                    assert not await phone.evaluate("document.documentElement.scrollWidth > innerWidth"), "phone layout overflows horizontally"
                    await phone.get_by_role("button", name="Complete sandbox checklist", exact=True).click()
                    assert "Complete the parked inspection" in await phone.locator("#driver-result").inner_text()
                    await phone.locator("#parked").check()
                    for check in await phone.locator(".driver-check").all():
                        await check.check()
                    await phone.get_by_role("button", name="Complete sandbox checklist", exact=True).click()
                    await expect(phone.locator("#next-task")).to_contain_text("PICKUP")
                    await expect(phone.locator("#cargo-list")).to_contain_text("pallet-")
                    await phone.screenshot(path=str(screenshots / "driver-phone.png"), full_page=True)
                    # Explicit file import proves the offline renderer uses exported
                    # dimensions and enforces read-only behavior, without fetching a service.
                    offline_page = await mobile.new_page()
                    offline_page.on("pageerror", lambda error: errors.append(str(error)))
                    await offline_page.route("http://testserver/**", intercept)
                    await offline_page.goto("http://testserver/")
                    await offline_page.locator("#manifest-file").set_input_files(str(manifest_path))
                    await expect(offline_page.locator("#connection")).to_contain_text("Offline")
                    await offline_page.locator("#twin canvas").wait_for()
                    assert await offline_page.locator("#next-stop").is_disabled()
                    cold_context = await browser.new_context(viewport={"width": 393, "height": 852}, offline=True)
                    cold = await cold_context.new_page()
                    cold.on("pageerror", lambda error: errors.append(str(error)))
                    await cold.goto(bundle_path.as_uri())
                    await expect(cold.locator("#connection")).to_contain_text("Offline")
                    await cold.locator("#twin canvas").wait_for()
                    assert await cold.locator("#next-stop").is_disabled()
                    # The same resource works without WebGL; placement instructions remain.
                    fallback = await browser.new_context(viewport={"width": 1024, "height": 768}, reduced_motion="reduce")
                    fallback_page = await fallback.new_page()
                    await fallback_page.add_init_script("const original=HTMLCanvasElement.prototype.getContext;HTMLCanvasElement.prototype.getContext=function(type,...args){return ['webgl','webgl2'].includes(type)?null:original.call(this,type,...args)};")
                    await connect(fallback_page)
                    await fallback_page.locator("#journey").wait_for()
                    await expect(fallback_page.locator("#twin")).to_contain_text("3D is unavailable")
                    invalid_token = await context.new_page()
                    await invalid_token.route("http://testserver/**", intercept)
                    await invalid_token.goto("http://testserver/")
                    await invalid_token.get_by_label("Local access token", exact=True).fill("invalid")
                    await invalid_token.get_by_role("button", name="Connect", exact=True).click()
                    await expect(invalid_token.locator("#notice")).to_be_visible()
                    await expect(invalid_token.locator("#notice")).to_contain_text("authorization required")
                    await browser.close()
            if errors:
                raise AssertionError("browser errors: " + repr(errors))
            print(json.dumps(dict(status="passed", checks=["real REST import/optimize/review/export", "wide layout", "phone driver layout",
                "WebGL cargo rendering", "operator dialog", "persisted parked checklist", "offline read-only manifest", "cold offline HTML app with no network"], screenshots=str(screenshots))))
        finally:
            cache.close()


if __name__ == "__main__":
    asyncio.run(main())
