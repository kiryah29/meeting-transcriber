import asyncio
from playwright.async_api import async_playwright
URL = "file:///home/claude/meeting-transcriber/app/dist/index.html"
async def main():
    res = {}
    async with async_playwright() as p:
        b = await p.chromium.launch()
        pg = await b.new_page(viewport={"width": 1200, "height": 900})
        errs = []; pg.on("pageerror", lambda e: errs.append(str(e)))
        await pg.goto(URL + "#demo-fresh"); await pg.wait_for_timeout(500)
        res["base_model_listed"] = "ggml-base-q5_1.bin" in (await pg.inner_text("#setup-list"))
        pg = await b.new_page(viewport={"width": 1200, "height": 900}); pg.on("pageerror", lambda e: errs.append(str(e)))
        await pg.goto(URL + "#demo"); await pg.wait_for_timeout(500)
        await pg.fill("#title", "- standup"); await pg.click("#rec-btn"); await pg.wait_for_timeout(1200)
        args = await pg.evaluate("window.__demo.spawns.map(s => s.args)")
        res["dash_title"] = any("--title=- standup" in a for a in args)
        await pg.click("#rec-btn"); await pg.wait_for_timeout(4500)
        await pg.click("nav button[data-tab=meetings]")
        await pg.click("#mlist button:has-text(\"Weekly sync\")"); await pg.wait_for_timeout(200)
        n0 = await pg.evaluate("window.__demo.spawns.length")
        await pg.dblclick("#meeting button:has-text(\"Finish\")"); await pg.wait_for_timeout(300)
        res["single_finalize"] = (await pg.evaluate("window.__demo.spawns.length")) - n0 == 1
        res["progress_visible_on_meetings"] = await pg.is_visible("#proc")
        await pg.wait_for_timeout(3500)
        await pg.click("#mlist button:has-text(\"Old notes\")"); await pg.wait_for_timeout(200)
        res["no_redo_without_audio"] = await pg.locator("text=Transcribe and summarize again").count() == 0
        await pg.click("nav button[data-tab=record]")
        await pg.fill("#title", "fail-start"); await pg.click("#rec-btn"); await pg.wait_for_timeout(500)
        res["recovers_from_spawn_error"] = (await pg.inner_text("#rec-btn")) == "Start recording" and await pg.is_enabled("#rec-btn")
        res["errors"] = errs
        await b.close()
    print(res)
asyncio.run(main())
