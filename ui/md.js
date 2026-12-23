// MOD 轻量 Markdown 渲染与代码高亮（离线、无依赖；公式交给本地 KaTeX）。
// 所有用户 / 模型文本都先转义，再按规则生成有限的 HTML 标签，不会执行模型输出里的 HTML。
(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.ModMarkdown = api;
})(globalThis, function () {
  "use strict";

  const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

  // ------------------------------------------------------------ 代码高亮
  const KEYWORDS = {
    common: "if else for while do return break continue switch case default try catch finally throw new class extends import export from as async await yield function const let var true false null undefined this super typeof instanceof in of delete void static public private protected interface enum type implements package",
    py: "def class if elif else for while return import from as with try except finally raise lambda yield pass break continue global nonlocal True False None and or not is in async await print self",
    rs: "fn let mut pub struct enum impl trait use mod crate self Self match if else loop while for in return break continue as ref move where unsafe async await dyn const static type true false Some None Ok Err",
    go: "func package import var const type struct interface map chan go defer select range return if else for switch case default break continue true false nil",
    sql: "select from where insert into values update set delete create table drop alter join left right inner outer on group by order having limit and or not null as distinct count sum avg min max union all primary key",
    sh: "if then else elif fi for in do done while case esac function return export local echo cd ls rm cp mv mkdir sudo set",
  };
  const ALIASES = { js: "common", javascript: "common", ts: "common", typescript: "common", jsx: "common", tsx: "common", java: "common", c: "common", cpp: "common", "c++": "common", cs: "common", csharp: "common", php: "common", swift: "common", kotlin: "common", dart: "common", python: "py", py: "py", rust: "rs", rs: "rs", go: "go", golang: "go", sql: "sql", bash: "sh", sh: "sh", shell: "sh", zsh: "sh", powershell: "sh", ps1: "sh" };

  function highlight(code, lang) {
    const l = String(lang || "").toLowerCase();
    const text = String(code ?? "");
    if (["html", "xml", "svg", "vue"].includes(l)) {
      return esc(text).replace(/(&lt;\/?)([\w:-]+)/g, '$1<span class="t-tag">$2</span>').replace(/([\w:-]+)=(&quot;.*?&quot;)/g, '<span class="t-attr">$1</span>=<span class="t-str">$2</span>');
    }
    if (l === "json") {
      return esc(text).replace(/(&quot;(?:[^&]|&(?!quot;))*?&quot;)(\s*:)?/g, (m, s, colon) => colon ? `<span class="t-attr">${s}</span>${colon}` : `<span class="t-str">${s}</span>`).replace(/\b(-?\d+\.?\d*(?:e[+-]?\d+)?|true|false|null)\b/g, '<span class="t-num">$1</span>');
    }
    const words = new Set((KEYWORDS[ALIASES[l] || "common"] + " " + (ALIASES[l] && ALIASES[l] !== "common" ? "" : "")).split(/\s+/));
    const lineComment = ["py", "sh"].includes(ALIASES[l]) ? "#" : ALIASES[l] === "sql" ? "--" : "//";
    let out = "";
    let i = 0;
    const n = text.length;
    while (i < n) {
      const rest = text.slice(i);
      let m;
      if (rest.startsWith(lineComment) || (lineComment !== "#" && rest.startsWith("#") && /^#(include|define|pragma|!)/.test(rest))) {
        const end = text.indexOf("\n", i);
        const piece = end < 0 ? text.slice(i) : text.slice(i, end);
        out += `<span class="t-com">${esc(piece)}</span>`; i += piece.length; continue;
      }
      if (rest.startsWith("/*")) {
        const end = text.indexOf("*/", i + 2);
        const piece = end < 0 ? text.slice(i) : text.slice(i, end + 2);
        out += `<span class="t-com">${esc(piece)}</span>`; i += piece.length; continue;
      }
      if ((m = /^("""[\s\S]*?"""|'''[\s\S]*?'''|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'|`(?:\\.|[^`\\])*`)/.exec(rest))) {
        out += `<span class="t-str">${esc(m[0])}</span>`; i += m[0].length; continue;
      }
      if ((m = /^(0x[\da-f]+|\d+\.?\d*(?:e[+-]?\d+)?)/i.exec(rest))) {
        out += `<span class="t-num">${esc(m[0])}</span>`; i += m[0].length; continue;
      }
      if ((m = /^[A-Za-z_$][\w$]*/.exec(rest))) {
        const w = m[0];
        const after = text.slice(i + w.length).match(/^\s*\(/);
        if (words.has(w) || words.has(w.toLowerCase()) && ALIASES[l] === "sql") out += `<span class="t-kw">${esc(w)}</span>`;
        else if (after) out += `<span class="t-fn">${esc(w)}</span>`;
        else if (/^[A-Z][a-z]\w*/.test(w)) out += `<span class="t-type">${esc(w)}</span>`;
        else out += esc(w);
        i += w.length; continue;
      }
      out += esc(text[i]); i += 1;
    }
    return out;
  }

  // ------------------------------------------------------------ 行内
  function safeUrl(url) {
    const u = String(url || "").trim();
    return /^(https?:|mailto:)/i.test(u) ? u : "";
  }

  function renderMath(tex, display) {
    const katex = globalThis.katex;
    if (katex?.renderToString) {
      try { return katex.renderToString(tex, { displayMode: display, throwOnError: false, output: "html" }); } catch { /* 原样显示 */ }
    }
    return `<code class="math${display ? " block" : ""}">${esc(tex)}</code>`;
  }

  function inline(src) {
    const slots = [];
    const hold = (html) => { slots.push(html); return `\u0000${slots.length - 1}\u0000`; };
    let s = String(src);
    s = s.replace(/`([^`\n]+)`/g, (_, c) => hold(`<code>${esc(c)}</code>`));
    s = s.replace(/\\\((.+?)\\\)/g, (_, t) => hold(renderMath(t, false)));
    s = s.replace(/(^|[^\\$])\$([^\s$](?:[^$\n]*?[^\s$])?)\$(?!\d)/g, (_, pre, t) => pre + hold(renderMath(t, false)));
    s = s.replace(/!\[([^\]]*)\]\(([^)\s]+)\)/g, (_, alt, url) => {
      const u = /^(https?:|data:image\/)/i.test(url) ? url : "";
      return u ? hold(`<img src="${esc(u)}" alt="${esc(alt)}" loading="lazy">`) : esc(alt);
    });
    s = s.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_, text, url) => {
      const u = safeUrl(url);
      return u ? hold(`<a href="${esc(u)}" target="_blank" rel="noopener noreferrer">${esc(text)}</a>`) : esc(text);
    });
    s = s.replace(/<(https?:\/\/[^>\s]+)>/g, (_, url) => hold(`<a href="${esc(url)}" target="_blank" rel="noopener noreferrer">${esc(url)}</a>`));
    s = esc(s);
    s = s.replace(/\*\*\*(.+?)\*\*\*/g, "<strong><em>$1</em></strong>")
      .replace(/\*\*(.+?)\*\*/g, "<strong>$1</strong>")
      .replace(/__(.+?)__/g, "<strong>$1</strong>")
      .replace(/(^|[^*\w])\*(?!\s)(.+?)\*(?!\w)/g, "$1<em>$2</em>")
      .replace(/~~(.+?)~~/g, "<del>$1</del>")
      .replace(/\[(\d{1,2})\]/g, '<sup class="cite">[$1]</sup>');
    return s.replace(/\u0000(\d+)\u0000/g, (_, n) => slots[Number(n)]);
  }

  // ------------------------------------------------------------ 块级
  function render(markdown, options = {}) {
    const codes = [];
    const lines = String(markdown ?? "").replace(/\r\n?/g, "\n").split("\n");
    const out = [];
    let i = 0;
    let para = [];
    const flush = () => { if (para.length) { out.push(`<p>${inline(para.join("\n")).replace(/\n/g, "<br>")}</p>`); para = []; } };
    while (i < lines.length) {
      const line = lines[i];
      let m;
      if ((m = /^\s*(```|~~~)\s*([\w+#.-]*)/.exec(line))) {
        flush();
        const fence = m[1];
        const lang = m[2] || "";
        const body = [];
        i += 1;
        while (i < lines.length && !lines[i].trim().startsWith(fence)) { body.push(lines[i]); i += 1; }
        i += 1;
        const code = body.join("\n");
        const index = codes.push({ lang, code }) - 1;
        out.push(`<div class="md-code" data-code-index="${index}"><div class="md-code-bar"><span>${esc(lang || "text")}</span><span class="md-code-actions"><button type="button" data-md-copy="${index}">复制</button><button type="button" data-md-download="${index}">下载</button>${["html", "svg"].includes(lang.toLowerCase()) ? `<button type="button" data-md-preview="${index}">运行预览</button>` : ""}</span></div><pre><code class="lang-${esc(lang)}">${highlight(code, lang)}</code></pre></div>`);
        continue;
      }
      if (/^\s*\$\$/.test(line)) {
        flush();
        let tex = line.replace(/^\s*\$\$/, "");
        if (tex.trim().endsWith("$$") && tex.trim().length > 2) { out.push(`<div class="md-math">${renderMath(tex.replace(/\$\$\s*$/, ""), true)}</div>`); i += 1; continue; }
        const body = [tex];
        i += 1;
        while (i < lines.length && !/\$\$\s*$/.test(lines[i])) { body.push(lines[i]); i += 1; }
        if (i < lines.length) body.push(lines[i].replace(/\$\$\s*$/, ""));
        i += 1;
        out.push(`<div class="md-math">${renderMath(body.join("\n").trim(), true)}</div>`);
        continue;
      }
      if (/^\s*\\\[/.test(line)) {
        flush();
        const body = [line.replace(/^\s*\\\[/, "")];
        i += 1;
        while (i < lines.length && !/\\\]\s*$/.test(body[body.length - 1])) { body.push(lines[i]); i += 1; }
        out.push(`<div class="md-math">${renderMath(body.join("\n").replace(/\\\]\s*$/, "").trim(), true)}</div>`);
        continue;
      }
      if ((m = /^(#{1,6})\s+(.*)$/.exec(line))) { flush(); out.push(`<h${m[1].length}>${inline(m[2].replace(/\s+#+\s*$/, ""))}</h${m[1].length}>`); i += 1; continue; }
      if (/^\s*([-*_])\s*(\1\s*){2,}$/.test(line)) { flush(); out.push("<hr>"); i += 1; continue; }
      if (/^\s*>/.test(line)) {
        flush();
        const body = [];
        while (i < lines.length && /^\s*>/.test(lines[i])) { body.push(lines[i].replace(/^\s*>\s?/, "")); i += 1; }
        out.push(`<blockquote>${render(body.join("\n"), options).html}</blockquote>`);
        continue;
      }
      if (/^\s*\|.*\|\s*$/.test(line) && i + 1 < lines.length && /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/.test(lines[i + 1])) {
        flush();
        const cells = (row) => row.trim().replace(/^\|/, "").replace(/\|$/, "").split("|").map((c) => c.trim());
        const head = cells(line);
        const aligns = cells(lines[i + 1]).map((c) => (c.startsWith(":") && c.endsWith(":") ? "center" : c.endsWith(":") ? "right" : ""));
        i += 2;
        const rows = [];
        while (i < lines.length && /^\s*\|.*\|\s*$/.test(lines[i])) { rows.push(cells(lines[i])); i += 1; }
        const td = (tag, c, k) => `<${tag}${aligns[k] ? ` style="text-align:${aligns[k]}"` : ""}>${inline(c)}</${tag}>`;
        out.push(`<div class="md-table"><table><thead><tr>${head.map((c, k) => td("th", c, k)).join("")}</tr></thead><tbody>${rows.map((r) => `<tr>${head.map((_, k) => td("td", r[k] || "", k)).join("")}</tr>`).join("")}</tbody></table></div>`);
        continue;
      }
      if ((m = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/.exec(line))) {
        flush();
        const ordered = /\d/.test(m[2]);
        const items = [];
        const baseIndent = m[1].length;
        while (i < lines.length) {
          const lm = /^(\s*)([-*+]|\d+[.)])\s+(.*)$/.exec(lines[i]);
          if (lm && lm[1].length <= baseIndent + 1) { items.push([lm[3]]); i += 1; continue; }
          if (items.length && lines[i].trim() && /^\s{2,}/.test(lines[i])) { items[items.length - 1].push(lines[i].replace(/^\s{2,4}/, "")); i += 1; continue; }
          break;
        }
        const li = items.map((parts) => {
          const first = parts[0].replace(/^\[( |x|X)\]\s+/, (_, c) => `<input type="checkbox" disabled${c.trim() ? " checked" : ""}> `);
          const restMd = parts.slice(1).join("\n");
          const firstHtml = first.startsWith("<input") ? first.replace(/(> )(.*)$/, (_, a, t) => a + inline(t)) : inline(first);
          return `<li>${firstHtml}${restMd ? render(restMd, options).html : ""}</li>`;
        }).join("");
        out.push(ordered ? `<ol>${li}</ol>` : `<ul>${li}</ul>`);
        continue;
      }
      if (!line.trim()) { flush(); i += 1; continue; }
      para.push(line);
      i += 1;
    }
    flush();
    return { html: out.join("\n"), codes };
  }

  return { render, highlight, inline, esc };
});
