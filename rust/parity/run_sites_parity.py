"""magic-sites parity：Python sites.py vs Rust CLI 逐条对拍。"""
import json
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, ROOT)
os.environ.setdefault("MAGIC_VIDEO_DATA_DIR", os.path.join(ROOT, "data", "_parity_tmp"))

import html  # noqa: E402
from app import sites  # noqa: E402

CLI = os.path.join(ROOT, "rust", "target", "debug", "sites_parity_cli.exe")

AGE_HTML = """<div class="card cata_video_item special">
  <a href="/v/1" class="d-block" title="葬送的芙莉莲 &amp; 第二季">
    <img class="video_thumbs x" src="https://holder/x.png" data-original="https://gimg2.baidu.com/image?src=https%3A%2F%2Fcdn.aqdstatic.com%2Freal.jpg&amp;x=1">
  </a>
  <span class="video_play_status">第10集(完结)</span>
</div>
<div class="card cata_video_item">
  <a href="//www.agedm.io/v/2" class="d-block" title="哥布林杀手 S2">
    <img class="video_thumbs" src="holder2.jpg" data-original="https://cdn.aqdstatic.com/goblin.jpg">
  </a>
</div>
<div class="card cata_video_item"><a href="/v/3" class="d-block" title="无图测试"></a></div>
"""

SEED_HTML = """<a class="image" href="/detail/1"><img src="https://cdn.seeduck.cc/a.jpg"></a>
<h2>间谍过家家 #剧场版</h2>
<li>2023 / 动画 / 喜剧</li>
<a class="image" href="https://seeduck.cc/detail/2"><img src="https://cdn.seeduck.cc/b.jpg"></a>
<h2>葬送的芙莉莲</h2>
<a class="image" href="/detail/3"><img src="holder.jpg"></a>
<h2>无有效图</h2>
"""

SEED_LEGACY = """<a title="旧结构测试" class="image"><img src="https://cdn.seeduck.cc/old.jpg"></a>
"""

TITLES = [
    "", "葬送的芙莉莲", "A &amp; B &lt;C&gt; &#39;D&#39; &nbsp; E",
    "&#x4E2D;&#25991; &copy; 2024", "<b>A#B</b> &amp; C", "plain text",
]


def main():
    reqs = []
    expected = []
    for t in TITLES:
        for op in ("unescape", "clean_title"):
            reqs.append({"op": op, "text": t})
            expected.append(html.unescape(t).strip() if op == "unescape" else sites.clean_title(t))
    for src in ("agedm", "seeduck"):
        for kw in ("葬送的芙莉莲", "A B&C", "中文 测试"):
            reqs.append({"op": "search_url", "source": src, "text": kw})
            expected.append(sites.search_url(src, kw))
    for src in ("agedm", "seeduck"):
        for href in ("/detail/1", "//cdn.x/a.jpg", "http://x.cc/a", "https://x.cc/a", "relative"):
            reqs.append({"op": "absolute_url", "source": src, "text": href})
            expected.append(sites.absolute_url(src, href))

    for op, text in [("blocks", AGE_HTML), ("age_entries", AGE_HTML)]:
        reqs.append({"op": op, "text": text})
        expected.append(sites.blocks(text) if op == "blocks" else sites.age_entries(text))
    block = sites.blocks(AGE_HTML)[0]
    for op in ("image_urls", "age_candidates"):
        reqs.append({"op": op, "text": block})
        expected.append(sites.image_urls(block) if op == "image_urls" else sites.age_candidates(block))

    for req_image in (False, True):
        reqs.append({"op": "seeduck_entries", "text": SEED_HTML,
                     "require_image": req_image, "legacy": True})
        expected.append(sites.seeduck_entries(SEED_HTML, require_image=req_image, legacy=True))
    reqs.append({"op": "seeduck_entries", "text": SEED_LEGACY,
                 "require_image": False, "legacy": True})
    expected.append(sites.seeduck_entries(SEED_LEGACY, require_image=False, legacy=True))

    proc = subprocess.run(
        [CLI], input="\n".join(json.dumps(r, ensure_ascii=False) for r in reqs) + "\n",
        text=True, encoding="utf-8", capture_output=True,
    )
    if proc.returncode != 0:
        print("CLI failed:", proc.stderr)
        return 1
    lines = [ln for ln in proc.stdout.splitlines() if ln.strip()]
    if len(lines) != len(expected):
        print(f"count mismatch: {len(lines)} vs {len(expected)}")
        return 1

    bad = 0
    for req, exp, line in zip(reqs, expected, lines):
        got = json.loads(line)
        if got != exp:
            bad += 1
            if bad <= 15:
                print(f"MISMATCH {req['op']} {req.get('text','')[:50]!r}:\n  py={exp!r}\n  rs={got!r}")
    print(f"sites parity: {len(expected) - bad}/{len(expected)} 一致, {bad} 不一致")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
