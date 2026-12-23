const test = require("node:test");
const assert = require("node:assert/strict");
const { render, highlight, inline } = require("./md.js");

test("escapes raw HTML from model output", () => {
  const { html } = render("<script>alert(1)</script> **bold**");
  assert.ok(!html.includes("<script>"));
  assert.ok(html.includes("&lt;script&gt;"));
  assert.ok(html.includes("<strong>bold</strong>"));
});

test("renders headings, lists, tables, quotes and code blocks", () => {
  const md = "# 标题\n\n- 一\n- 二\n\n1. a\n2. b\n\n> 引用\n\n| a | b |\n|---|:-:|\n| 1 | 2 |\n\n```python\ndef f():\n    return 1  # c\n```";
  const { html, codes } = render(md);
  assert.match(html, /<h1>标题<\/h1>/);
  assert.match(html, /<ul><li>一<\/li><li>二<\/li><\/ul>/);
  assert.match(html, /<ol>/);
  assert.match(html, /<blockquote>/);
  assert.match(html, /<th>a<\/th>/);
  assert.match(html, /text-align:center/);
  assert.equal(codes.length, 1);
  assert.equal(codes[0].lang, "python");
  assert.match(html, /<span class="t-kw">def<\/span>/);
  assert.match(html, /<span class="t-com"># c<\/span>/);
});

test("links are limited to safe schemes", () => {
  assert.match(inline("[x](https://a.b)"), /href="https:\/\/a.b"/);
  assert.ok(!inline("[x](javascript:alert(1))").includes("href"));
});

test("math falls back to source when KaTeX is missing", () => {
  const { html } = render("能量 $E=mc^2$\n\n$$\n\\int_0^1 x dx\n$$");
  assert.match(html, /<code class="math">E=mc\^2<\/code>/);
  assert.match(html, /md-math/);
});

test("html code blocks get a preview button and citations become sup", () => {
  const { html } = render("```html\n<b>x</b>\n```\n结论[1]");
  assert.match(html, /data-md-preview="0"/);
  assert.match(html, /<sup class="cite">\[1\]<\/sup>/);
  assert.match(highlight('{"a": 1}', "json"), /t-attr/);
});
