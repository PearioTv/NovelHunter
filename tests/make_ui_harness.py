from pathlib import Path

source = Path("ui/index.html").read_text("utf-8")
source = source.replace('href="style.css"', 'href="/ui/style.css"')
source = source.replace('src="novel-hunter.png"', 'src="/ui/novel-hunter.png"')
source = source.replace(
    '<script src="app.js"></script>',
    '<script src="/tests/ui_harness/mock.js"></script>\n  <script src="/ui/app.js"></script>',
)
Path("tests/ui_harness/index.html").write_text(source, "utf-8")
print("generated", len(source))
