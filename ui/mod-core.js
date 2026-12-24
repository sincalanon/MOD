// MOD 1.0 扩展模块的公共工具：调用后端、提示、弹窗、Markdown 渲染、界面缩放 / 配色 / 全屏、繁体与英文界面。
(function () {
  "use strict";
  const tauri = window.__TAURI__;
  const MOD = (window.MOD = window.MOD || {});
  MOD.invoke = (cmd, args = {}) => (tauri?.core?.invoke ? tauri.core.invoke(cmd, args) : Promise.reject(new Error("请在 MOD 桌面应用里使用")));
  MOD.listen = (name, fn) => (tauri?.event?.listen ? tauri.event.listen(name, fn) : Promise.resolve(() => {}));
  MOD.esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
  MOD.store = {
    get(key, fallback) { try { const v = localStorage.getItem(`mod.${key}`); return v === null ? fallback : JSON.parse(v); } catch { return fallback; } },
    set(key, value) { try { localStorage.setItem(`mod.${key}`, JSON.stringify(value)); } catch { /* 存储已满时忽略 */ } },
  };
  MOD.toast = (message, type = "success") => {
    if (MOD.app?.showToast) return MOD.app.showToast(message, type);
    const box = document.getElementById("toast");
    if (!box) return;
    box.textContent = message; box.hidden = false; box.dataset.type = type;
    clearTimeout(MOD._toastTimer); MOD._toastTimer = setTimeout(() => { box.hidden = true; }, 3200);
  };
  MOD.uid = () => globalThis.crypto?.randomUUID?.() || `id-${Date.now()}-${Math.random().toString(16).slice(2)}`;
  MOD.fmtBytes = (n) => { const v = Number(n) || 0; if (v < 1024) return `${v} B`; const u = ["KB", "MB", "GB", "TB"]; let x = v / 1024; let i = 0; while (x >= 1024 && i < u.length - 1) { x /= 1024; i += 1; } return `${x.toFixed(x >= 10 ? 0 : 1)} ${u[i]}`; };
  MOD.err = (e) => String(e?.message || e || "未知错误").slice(0, 600);

  // ------------------------------------------------------------ 弹窗
  MOD.modal = (title, bodyHtml, { wide = false, onOpen } = {}) => {
    const wrap = document.createElement("div");
    wrap.className = "mod-modal-mask";
    wrap.innerHTML = `<div class="mod-modal${wide ? " wide" : ""}" role="dialog" aria-modal="true" aria-label="${MOD.esc(title)}"><div class="mod-modal-head"><strong>${MOD.esc(title)}</strong><button type="button" class="mod-modal-close" aria-label="关闭">×</button></div><div class="mod-modal-body">${bodyHtml}</div></div>`;
    const close = () => { wrap.remove(); document.removeEventListener("keydown", onKey); };
    const onKey = (e) => { if (e.key === "Escape") close(); };
    wrap.addEventListener("click", (e) => { if (e.target === wrap || e.target.closest(".mod-modal-close")) close(); });
    document.addEventListener("keydown", onKey);
    document.body.append(wrap);
    onOpen?.(wrap.querySelector(".mod-modal-body"), close);
    return { el: wrap.querySelector(".mod-modal-body"), close };
  };
  MOD.confirm = (title, message) => new Promise((resolve) => {
    const m = MOD.modal(title, `<p class="mod-pre">${MOD.esc(message)}</p><div class="mod-row end"><button class="button secondary" data-no type="button">拒绝</button><button class="button primary" data-yes type="button">允许</button></div>`);
    m.el.querySelector("[data-yes]").onclick = () => { m.close(); resolve(true); };
    m.el.querySelector("[data-no]").onclick = () => { m.close(); resolve(false); };
    m.el.closest(".mod-modal-mask").addEventListener("click", (e) => { if (e.target.classList.contains("mod-modal-mask") || e.target.closest(".mod-modal-close")) resolve(false); });
  });

  // ------------------------------------------------------------ Markdown（代码块：复制 / 下载 / 运行预览）
  const codeStore = new Map();
  let codeSeq = 0;
  MOD.renderMarkdown = (text) => {
    if (!window.ModMarkdown) return MOD.esc(text);
    const { html, codes } = window.ModMarkdown.render(text);
    const base = codeSeq;
    codes.forEach((c, i) => codeStore.set(base + i, c));
    codeSeq += codes.length;
    if (codeStore.size > 2000) { for (const k of [...codeStore.keys()].slice(0, 1000)) codeStore.delete(k); }
    return html.replace(/data-(code-index|md-copy|md-download|md-preview)="(\d+)"/g, (_, kind, n) => `data-${kind}="${base + Number(n)}"`);
  };
  const extOf = (lang) => ({ python: "py", py: "py", javascript: "js", js: "js", typescript: "ts", ts: "ts", html: "html", css: "css", json: "json", rust: "rs", go: "go", java: "java", c: "c", cpp: "cpp", bash: "sh", sh: "sh", sql: "sql", markdown: "md", yaml: "yml", svg: "svg" }[String(lang).toLowerCase()] || "txt");
  document.addEventListener("click", async (e) => {
    const copy = e.target.closest("[data-md-copy]");
    const download = e.target.closest("[data-md-download]");
    const preview = e.target.closest("[data-md-preview]");
    const item = codeStore.get(Number((copy || download || preview)?.dataset.mdCopy ?? (copy || download || preview)?.dataset.mdDownload ?? (copy || download || preview)?.dataset.mdPreview));
    if (!item) return;
    if (copy) { try { await navigator.clipboard.writeText(item.code); MOD.toast("代码已复制"); } catch { MOD.toast("复制失败", "error"); } }
    if (download) { try { const p = await MOD.invoke("save_text_file", { name: `code.${extOf(item.lang)}`, content: item.code }); if (p) MOD.toast(`已保存：${p}`); } catch (err) { MOD.toast(MOD.err(err), "error"); } }
    if (preview) {
      const m = MOD.modal("运行预览（沙盒，不能访问本机）", `<iframe class="mod-preview" sandbox="allow-scripts" referrerpolicy="no-referrer"></iframe>`, { wide: true });
      m.el.querySelector("iframe").srcdoc = item.code;
    }
  });

  // ------------------------------------------------------------ 外观：缩放、配色、全屏、侧栏
  const applyZoom = (z) => { document.documentElement.style.zoom = String(z); };
  MOD.setZoom = (z) => { const v = Math.min(1.6, Math.max(0.7, Number(z) || 1)); MOD.store.set("zoom", v); applyZoom(v); };
  applyZoom(MOD.store.get("zoom", 1));
  MOD.PALETTES = [
    { id: "", name: "默认" }, { id: "ember", name: "余烬橙" }, { id: "forest", name: "松林绿" }, { id: "ocean", name: "深海蓝" }, { id: "grape", name: "葡萄紫" }, { id: "mono", name: "石墨灰" },
  ];
  MOD.setPalette = (id) => { MOD.store.set("palette", id || ""); if (id) document.documentElement.dataset.palette = id; else delete document.documentElement.dataset.palette; };
  MOD.setPalette(MOD.store.get("palette", ""));
  MOD.toggleFullscreen = async () => {
    try {
      const win = tauri?.window?.getCurrentWindow?.();
      if (win?.isFullscreen) { await win.setFullscreen(!(await win.isFullscreen())); return; }
    } catch { /* 回退到网页全屏 */ }
    if (document.fullscreenElement) document.exitFullscreen(); else document.documentElement.requestFullscreen?.();
  };
  document.addEventListener("keydown", (e) => { if (e.key === "F11") { e.preventDefault(); MOD.toggleFullscreen(); } });
  MOD.setSidebarCollapsed = (v) => {
    document.body.classList.toggle("sidebar-collapsed", v); MOD.store.set("sideCollapsed", v);
    const b = document.getElementById("side-collapse");
    if (b) { b.title = v ? "展开侧边栏" : "收起侧边栏"; b.setAttribute("aria-label", b.title); b.setAttribute("aria-expanded", String(!v)); const l = b.querySelector(".lbl"); if (l) l.textContent = v ? "展开" : "收起"; }
  };
  document.addEventListener("click", (e) => {
    if (e.target.closest("#side-collapse")) MOD.setSidebarCollapsed(!document.body.classList.contains("sidebar-collapsed"));
    if (e.target.closest("#side-fullscreen")) MOD.toggleFullscreen();
  });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", () => MOD.setSidebarCollapsed(MOD.store.get("sideCollapsed", false)));
  else MOD.setSidebarCollapsed(MOD.store.get("sideCollapsed", false));

  // ------------------------------------------------------------ 语言：简体（源）、繁体（OpenCC 整句转换）、英文（词典）
  const SKIP = "textarea, input, pre, code, .message-content, .mod-no-i18n, .chat-messages, .agent-messages, .mod-log, script, style";
  let converter = null;
  const originals = new WeakMap();
  const translateText = (text, lang) => {
    if (lang === "zh-TW") { converter = converter || (window.OpenCC ? window.OpenCC.Converter({ from: "cn", to: "tw" }) : null); return converter ? converter(text) : text; }
    if (lang === "en-US") { const t = text.trim(); const hit = MOD.EN?.[t]; return hit ? text.replace(t, hit) : text; }
    return text;
  };
  const walk = (node, lang) => {
    if (node.nodeType === 3) {
      if (!node.nodeValue.trim() || !/[\u4e00-\u9fff]/.test(originals.get(node) ?? node.nodeValue)) return;
      if (!originals.has(node)) originals.set(node, node.nodeValue);
      const next = translateText(originals.get(node), lang);
      if (node.nodeValue !== next) node.nodeValue = next;
      return;
    }
    if (node.nodeType !== 1 || node.matches?.(SKIP)) return;
    for (const attr of ["placeholder", "title", "aria-label"]) {
      const v = node.getAttribute?.(attr);
      if (v && /[\u4e00-\u9fff]/.test(v)) {
        const key = `data-zh-${attr}`;
        if (!node.hasAttribute(key)) node.setAttribute(key, v);
        node.setAttribute(attr, translateText(node.getAttribute(key), lang));
      }
    }
    for (const child of node.childNodes) walk(child, lang);
  };
  let observer = null;
  MOD.applyUiLanguage = (lang) => {
    MOD.lang = lang;
    document.documentElement.lang = lang === "en-US" ? "en" : lang;
    observer?.disconnect();
    if (lang === "zh-CN") {
      // 还原
      const restore = (node) => { if (node.nodeType === 3 && originals.has(node)) node.nodeValue = originals.get(node); else if (node.nodeType === 1) { for (const attr of ["placeholder", "title", "aria-label"]) { const k = `data-zh-${attr}`; if (node.hasAttribute?.(k)) node.setAttribute(attr, node.getAttribute(k)); } node.childNodes.forEach(restore); } };
      restore(document.body);
      return;
    }
    walk(document.body, lang);
    observer = new MutationObserver((records) => {
      observer.disconnect();
      for (const r of records) { r.addedNodes.forEach((n) => walk(n, lang)); if (r.type === "characterData" && r.target.parentElement && !r.target.parentElement.closest(SKIP)) { originals.delete(r.target); walk(r.target, lang); } }
      observer.observe(document.body, { childList: true, subtree: true, characterData: true });
    });
    observer.observe(document.body, { childList: true, subtree: true, characterData: true });
  };
})();
