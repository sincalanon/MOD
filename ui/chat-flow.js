// MOD 1.1 对话页的“选模型 → 自动加载 → 聊天”流程（参照 LocModel 的交互）：
// 顶部模型胶囊 + 下拉菜单（本地 GGUF / 第三方 API），空对话时的上手步骤，设置页里的 API 定位。
(function () {
  "use strict";
  const MOD = (window.MOD = window.MOD || {});
  const { invoke, esc, toast } = MOD;
  const $ = (s, r = document) => r.querySelector(s);
  const fmt = (n) => MOD.fmtBytes ? MOD.fmtBytes(n) : `${n}`;
  const app = () => MOD.app || {};
  const st = () => app().state || {};

  function pillState() {
    const s = st();
    const ext = MOD.chatExt;
    if (ext?.usingApi?.()) {
      const p = (ext.providers?.() || []).find((x) => x.id === ext.currentSource());
      return { state: "ready", text: `${p?.name || "API"} · ${p?.model || p?.models?.[0] || "未选模型"}` };
    }
    if (s.startingModel) return { state: "loading", text: `正在加载 ${s.startingModel}…` };
    if (s.runtime?.running) return { state: "ready", text: s.runtime.modelName || "本地模型" };
    if (s.runtime?.lastError) return { state: "error", text: "本地模型：启动失败，点这里重选" };
    return { state: "idle", text: "本地模型：还没有启动" };
  }

  function render() {
    const pill = $("#chat-model-pill");
    if (pill) {
      const p = pillState();
      pill.dataset.state = p.state;
      pill.querySelector(".pill-text").textContent = p.text;
      pill.title = p.text;
    }
    renderWelcome();
  }

  function renderWelcome() {
    const w = $("#chat-messages .welcome");
    if (!w) return;
    const s = st();
        const hasModel = (s.models || []).length > 0;
    const usingApi = MOD.chatExt?.usingApi?.();
    const running = s.runtime?.running || usingApi;
    let steps = w.querySelector(".chat-setup-steps");
    if (running) { steps?.remove(); return; }
    if (!steps) { steps = document.createElement("ol"); steps.className = "chat-setup-steps"; w.append(steps); }
    const li = (state, n, text, link) => `<li class="${state}"><b>${state === "done" ? "✓" : n}</b><span>${text}</span>${link || ""}</li>`;
    steps.innerHTML = [
      li(hasModel ? "done" : "now", 1, hasModel ? `已有 ${s.models.length} 个本地模型` : "下载一个模型（或导入 .gguf）", hasModel ? "" : `<a class="button primary" href="#models">去下载</a>`),
      li(hasModel ? "now" : "", 2, "点上方的模型名选择模型，或直接发送消息自动加载", hasModel ? `<button class="button secondary" type="button" data-open-model-menu>选择模型</button>` : ""),
      li("", 3, "开始对话；也可以在设置里添加 DeepSeek / 通义 / ModelScope 等 API", `<a class="text-link" href="#settings-api">添加 API</a>`),
    ].join("");
  }

  async function openMenu() {
    const menu = $("#chat-model-menu"); const pill = $("#chat-model-pill");
    if (!menu) return;
    if (!menu.hidden) { closeMenu(); return; }
    let models = st().models || [];
    try { models = await invoke("list_models"); if (st()) st().models = models; } catch { /* 用已有列表 */ }
    const s = st();
    const ext = MOD.chatExt;
    const current = ext?.usingApi?.() ? `api:${ext.currentSource()}` : (s.runtime?.running ? `local:${s.runtime.modelName}` : "");
    const providers = ext?.providers?.() || [];
    menu.innerHTML = `
      <h4>本地模型（llama.cpp，在这台电脑上运行）</h4>
      ${models.length ? models.map((m) => `<button class="cm-item${current === `local:${m.name}` ? " current" : ""}" type="button" role="menuitem" data-local="${esc(m.name)}"><span>${esc(m.name)}</span><small>${esc(fmt(m.sizeBytes || 0))}${current === `local:${m.name}` ? " · 运行中" : ""}</small></button>`).join("") : `<div class="cm-empty">还没有本地模型。到「模型」页下载一个推荐模型，或导入已有的 .gguf 文件。</div>`}
      <h4>第三方 API（联网）</h4>
      ${providers.length ? providers.map((p) => `<button class="cm-item${current === `api:${p.id}` ? " current" : ""}" type="button" role="menuitem" data-api="${esc(p.id)}"><span>${esc(p.name)}</span><small>${esc(p.model || p.models?.[0] || "未选模型")}</small></button>`).join("") : `<div class="cm-empty">还没有添加 API。</div>`}
      <div class="cm-links"><a class="button secondary" href="#models">下载模型</a><a class="button secondary" href="#settings-api">添加 / 管理 API</a>${s.runtime?.running ? `<button class="button danger" type="button" data-stop-local>停止本地模型</button>` : ""}</div>`;
    menu.hidden = false; pill?.setAttribute("aria-expanded", "true");
  }
  function closeMenu() { const menu = $("#chat-model-menu"); if (menu) menu.hidden = true; $("#chat-model-pill")?.setAttribute("aria-expanded", "false"); }

  async function chooseLocal(name) {
    closeMenu();
    if (MOD.chatExt?.usingApi?.()) await MOD.chatExt.setSource("local");
    const s = st();
    if (s.runtime?.running && s.runtime.modelName === name) { toast(`正在使用 ${name}`); render(); return; }
    if (s.busyChat) { toast("请等这次回答结束再切换模型", "error"); return; }
    if (s.runtime?.running && !window.confirm(`切换到「${name}」会停止当前模型并加载新模型，继续吗？`)) return;
    s.startingModel = name; render(); app().updateChatSendState?.();
    $("#chat-hint") && ($("#chat-hint").textContent = `正在加载 ${name}，第一次可能需要几十秒…`);
    const sel = $("#chat-model-select"); if (sel) sel.value = name;
    const runSel = $("#run-model-select"); if (runSel) runSel.value = name;
    try {
      if (s.runtime?.running) await invoke("stop_local_model");
      s.runtime = await invoke("start_local_model", { modelName: name, options: app().runOptions?.() || {} });
      toast(`模型已加载：${name}`);
    } catch (e) {
      const session = app().ensureSession?.();
      if (session) {
        session.messages.push({ role: "assistant", error: true, notice: true, noticeTitle: "模型没能启动", noticeDetail: MOD.err(e), content: `模型没能启动：${MOD.err(e)}`, actions: [["打开运行页查看", "#run"], ["检查引擎", "#overview"]], createdAt: Date.now(), source: "MOD" });
        app().saveSessions?.(); app().renderChat?.();
      }
      toast(`模型没能启动：${MOD.err(e).slice(0, 160)}`, "error");
    } finally {
      s.startingModel = null; await app().refreshRuntime?.(); app().updateChatSendState?.(); render();
      $("#chat-input")?.focus();
    }
  }

  document.addEventListener("click", async (e) => {
    if (e.target.closest("#chat-model-pill") || e.target.closest("[data-open-model-menu]")) { e.stopPropagation(); await openMenu(); return; }
    const local = e.target.closest("#chat-model-menu [data-local]");
    if (local) { await chooseLocal(local.dataset.local); return; }
    const api = e.target.closest("#chat-model-menu [data-api]");
    if (api) { closeMenu(); await MOD.chatExt?.setSource?.(api.dataset.api); render(); app().updateChatSendState?.(); toast("已切换到 API；消息会发送到该服务"); return; }
    if (e.target.closest("#chat-model-menu [data-stop-local]")) { closeMenu(); try { await invoke("stop_local_model"); } catch (err) { toast(MOD.err(err), "error"); } await app().refreshRuntime?.(); render(); return; }
    if (!e.target.closest("#chat-model-menu")) closeMenu();
    else if (e.target.closest("#chat-model-menu a")) closeMenu();
  });
  document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeMenu(); });

  // #settings-api：打开设置页并定位到「模型来源：第三方 API」
  function onHash() {
    if (location.hash === "#settings-api") {
      location.replace("#settings");
      let tries = 0;
      const t = setInterval(() => { const card = document.getElementById("mod-api-card"); tries += 1; if (card || tries > 20) { clearInterval(t); card?.scrollIntoView({ behavior: "smooth", block: "start" }); card?.classList.add("mod-flash"); setTimeout(() => card?.classList.remove("mod-flash"), 1600); } }, 120);
    }
    if (location.hash === "#chat") setTimeout(render, 50);
  }
  window.addEventListener("hashchange", onHash);

  MOD.chatFlow = { render, openMenu, closeMenu };
  const boot = () => { onHash(); render(); setInterval(() => { if (document.body.dataset.page === "chat") render(); }, 2500); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", boot); else boot();
})();
