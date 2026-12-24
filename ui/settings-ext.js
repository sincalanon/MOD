// MOD 设置扩展：第三方 API（模型来源）、外部画图后端（ComfyUI / WebUI）、外观与系统、对话备份；运行页的视觉投影（mmproj）。
(function () {
  "use strict";
  const MOD = window.MOD;
  const { invoke, esc, toast, store } = MOD;
  const $ = (s, r = document) => r.querySelector(s);

  const API_PRESETS = [
    { name: "DeepSeek", baseUrl: "https://api.deepseek.com/v1", models: ["deepseek-chat", "deepseek-reasoner"], site: "https://platform.deepseek.com/api_keys" },
    { name: "阿里通义（百炼）", baseUrl: "https://dashscope.aliyuncs.com/compatible-mode/v1", models: ["qwen-plus", "qwen-max"], site: "https://bailian.console.aliyun.com/" },
    { name: "Kimi（月之暗面）", baseUrl: "https://api.moonshot.cn/v1", models: [], site: "https://platform.moonshot.cn/console/api-keys" },
    { name: "智谱 GLM", baseUrl: "https://open.bigmodel.cn/api/paas/v4", models: [], site: "https://open.bigmodel.cn/usercenter/apikeys" },
    { name: "魔搭 ModelScope", baseUrl: "https://api-inference.modelscope.cn/v1", models: [], site: "https://modelscope.cn/my/myaccesstoken" },
    { name: "硅基流动", baseUrl: "https://api.siliconflow.cn/v1", models: [], site: "https://cloud.siliconflow.cn/account/ak" },
    { name: "OpenRouter", baseUrl: "https://openrouter.ai/api/v1", models: [], site: "https://openrouter.ai/keys" },
    { name: "OpenAI", baseUrl: "https://api.openai.com/v1", models: [], site: "https://platform.openai.com/api-keys" },
    { name: "Google Gemini", baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai", models: [], site: "https://aistudio.google.com/apikey" },
    { name: "Anthropic Claude", baseUrl: "https://api.anthropic.com/v1", models: [], site: "https://console.anthropic.com/settings/keys" },
    { name: "Ollama（本机）", baseUrl: "http://127.0.0.1:11434/v1", models: [], site: "" },
    { name: "LM Studio（本机）", baseUrl: "http://127.0.0.1:1234/v1", models: [], site: "" },
    { name: "自定义 OpenAI 兼容", baseUrl: "", models: [], site: "" },
  ];

  let ext = null;
  async function load() { ext = await invoke("ext_settings").catch(() => ({ providers: [], source: "local", comfy: { workflows: [] } })); render(); }

  function card(id, title, body) { return `<article class="card" id="${id}"><h2>${esc(title)}</h2>${body}</article>`; }

  function providersHtml() {
    const list = ext.providers || [];
    return `${list.length ? list.map((p, i) => `<div class="mod-list-row"><div><b>${esc(p.name)}</b> <small class="muted mod-no-i18n">${esc(p.baseUrl)}</small><br><small>模型：${esc(p.model || p.models?.[0] || "未选择")}${p.apiKey ? " · 已填 Key" : " · 未填 Key"}</small></div><div class="mod-row"><button class="text-button" type="button" data-api-edit="${i}">编辑</button><button class="text-button danger" type="button" data-api-del="${i}">删除</button></div></div>`).join("") : `<p class="muted">还没有添加第三方 API。添加后可在对话页顶部切换「模型来源」。</p>`}
      <div class="mod-row"><select id="mod-api-preset">${API_PRESETS.map((p, i) => `<option value="${i}">${esc(p.name)}</option>`).join("")}</select><button class="button secondary" type="button" id="mod-api-add">＋ 添加</button></div>
      <p class="muted tiny">Key 只保存在本机（应用数据目录），请求由 MOD 直接发给对应服务；使用第三方 API 时对话内容会发送到该服务。</p>`;
  }

  function editProvider(index) {
    const isNew = index < 0;
    const preset = isNew ? API_PRESETS[Number($("#mod-api-preset").value)] : null;
    const p = isNew ? { id: `api-${Date.now()}`, name: preset.name, baseUrl: preset.baseUrl, apiKey: "", models: preset.models, model: preset.models[0] || "" } : { ...ext.providers[index] };
    const m = MOD.modal(isNew ? "添加第三方 API" : "编辑 API", `
      <label>名字<input class="input" id="pa-name" value="${esc(p.name)}"></label>
      <label>API 地址（OpenAI 兼容，通常以 /v1 结尾）<input class="input mod-no-i18n" id="pa-url" value="${esc(p.baseUrl)}"></label>
      <label>API Key ${preset?.site ? `<a class="text-link tiny" href="${esc(preset.site)}" target="_blank" rel="noopener noreferrer">去获取 ↗</a>` : ""}<input class="input mod-no-i18n" id="pa-key" type="password" value="${esc(p.apiKey)}" autocomplete="off"></label>
      <label>模型<div class="input-with-button"><input class="input mod-no-i18n" id="pa-model" list="pa-models" value="${esc(p.model)}"><button class="button secondary" type="button" id="pa-fetch">获取列表</button></div><datalist id="pa-models">${(p.models || []).map((x) => `<option value="${esc(x)}">`).join("")}</datalist></label>
      <p class="muted tiny" id="pa-test-result" aria-live="polite"></p>
      <div class="mod-row end"><button class="button secondary" type="button" id="pa-test">测试对话</button><button class="button primary" type="button" id="pa-save">保存</button></div>`);
    m.el.querySelector("#pa-test").onclick = async () => {
      const out = m.el.querySelector("#pa-test-result");
      out.textContent = "正在发送一条测试消息…";
      try {
        const r = await invoke("api_test", { baseUrl: m.el.querySelector("#pa-url").value.trim(), apiKey: m.el.querySelector("#pa-key").value.trim(), model: m.el.querySelector("#pa-model").value.trim() });
        out.textContent = `✔ 连接正常：${String(r).slice(0, 120)}`;
      } catch (e) { out.textContent = `✘ ${MOD.err(e)}`; }
    };
    m.el.querySelector("#pa-fetch").onclick = async () => {
      try {
        const models = await invoke("api_models", { baseUrl: m.el.querySelector("#pa-url").value.trim(), apiKey: m.el.querySelector("#pa-key").value.trim() });
        p.models = models.slice(0, 500);
        m.el.querySelector("#pa-models").innerHTML = p.models.map((x) => `<option value="${esc(x)}">`).join("");
        if (!m.el.querySelector("#pa-model").value && p.models[0]) m.el.querySelector("#pa-model").value = p.models[0];
        toast(`获取到 ${models.length} 个模型`);
      } catch (e) { toast(MOD.err(e), "error"); }
    };
    m.el.querySelector("#pa-save").onclick = async () => {
      Object.assign(p, { name: m.el.querySelector("#pa-name").value.trim(), baseUrl: m.el.querySelector("#pa-url").value.trim(), apiKey: m.el.querySelector("#pa-key").value.trim(), model: m.el.querySelector("#pa-model").value.trim() });
      const list = [...(ext.providers || [])];
      if (isNew) list.push(p); else list[index] = p;
      try { await invoke("api_save", { providers: list, source: ext.source || "local" }); m.close(); toast("已保存"); await load(); MOD.chatExt?.reload?.(); } catch (e) { toast(MOD.err(e), "error"); }
    };
  }

  function externalHtml() {
    const c = ext.comfy || { workflows: [], webui: {} };
    return `<h3>ComfyUI</h3><p class="muted tiny">连接你自己运行的 ComfyUI，用它的工作流画图、生成视频、对口型（InfiniteTalk 等 PyTorch 模型）。工作流需用 ComfyUI 菜单「Workflow → Export (API)」导出；MOD 会自动填提示词、尺寸、步数、种子、时长、图片和音频。</p>
      <div class="input-with-button"><input id="cf-url" class="mod-no-i18n" placeholder="http://127.0.0.1:8188" value="${esc(c.url || "")}"><button class="button secondary" type="button" id="cf-test">测试</button><button class="button secondary" type="button" id="cf-save">保存</button></div>
      <div class="mod-list">${(c.workflows || []).map((w) => `<div class="mod-list-row"><div><b>${esc(w.name)}</b> <small class="muted">${w.fields.images.length} 个图片输入 · ${w.fields.audios.length} 个音频输入${w.fields.positive ? "" : " · 未找到提示词节点"}</small></div><div class="mod-row"><select data-wf-kind="${esc(w.id)}"><option value="image" ${w.kind === "image" ? "selected" : ""}>画图</option><option value="video" ${w.kind === "video" ? "selected" : ""}>视频</option><option value="lipsync" ${w.kind === "lipsync" ? "selected" : ""}>对口型</option></select><button class="text-button danger" type="button" data-wf-del="${esc(w.id)}">删除</button></div></div>`).join("")}</div>
      <div class="mod-row"><button class="button secondary" type="button" id="cf-import">导入工作流（.json）</button></div>
      <h3>Stable Diffusion WebUI（A1111 / Forge）</h3><p class="muted tiny">WebUI 启动时需要加 <code>--api</code>。</p>
      <div class="mod-row wrap"><input id="wu-url" class="grow mod-no-i18n" placeholder="http://127.0.0.1:7860" value="${esc(c.webui?.url || "")}"><input id="wu-auth" class="mod-no-i18n" placeholder="用户名:密码（可选）" value="${esc(c.webui?.auth || "")}"></div>
      <div class="mod-row wrap"><input id="wu-model" class="grow mod-no-i18n" list="wu-models" placeholder="模型（留空用 WebUI 当前模型）" value="${esc(c.webui?.model || "")}"><datalist id="wu-models"></datalist><button class="button secondary" type="button" id="wu-test">测试并获取模型</button><button class="button secondary" type="button" id="wu-save">保存</button></div>`;
  }

  function systemHtml() {
    const zoom = store.get("zoom", 1);
    return `<label>界面缩放 <b id="mod-zoom-v">${Math.round(zoom * 100)}%</b><input type="range" id="mod-zoom" min="0.7" max="1.6" step="0.05" value="${zoom}"></label>
      <label for="mod-palette">配色</label><select id="mod-palette">${MOD.PALETTES.map((p) => `<option value="${p.id}">${esc(p.name)}</option>`).join("")}</select>
      <label class="mod-check"><input type="checkbox" id="mod-autostart"> 开机自动启动（启动后最小化到托盘）</label>
      <label class="mod-check"><input type="checkbox" id="mod-tray" ${ext.closeToTray ? "checked" : ""}> 关闭窗口时最小化到托盘（定时任务、远程访问继续运行）</label>
      <div class="mod-row"><button class="button secondary" type="button" id="mod-fullscreen">全屏（F11）</button><button class="button secondary" type="button" id="mod-about">关于 MOD</button></div>`;
  }

  function backupHtml() {
    return `<p class="muted tiny">每天自动把对话备份一份到应用数据目录（保留 14 天）；也可以导出全部对话或从备份恢复。</p>
      <div class="mod-row wrap"><button class="button secondary" type="button" id="bk-now">立即备份</button><button class="button secondary" type="button" id="bk-export">导出全部对话（JSON）</button><select id="bk-list"></select><button class="button secondary" type="button" id="bk-restore">从备份恢复</button></div>`;
  }

  function render() {
    const form = $("#settings-form");
    if (!form || !ext) return;
    let host = $("#mod-settings-ext");
    if (!host) { host = document.createElement("div"); host.id = "mod-settings-ext"; host.className = "settings-stack"; form.after(host); }
    host.innerHTML = card("mod-api-card", "模型来源：第三方 API", providersHtml()) + card("mod-external-card", "外部画图后端", externalHtml()) + card("mod-system-card", "外观与系统", systemHtml()) + card("mod-backup-card", "对话备份", backupHtml());
    $("#mod-palette").value = store.get("palette", "");
    invoke("get_autostart").then((v) => { const el = $("#mod-autostart"); if (el) el.checked = v; }).catch(() => {});
    invoke("chats_backups").then((list) => { const el = $("#bk-list"); if (el) el.innerHTML = list.length ? list.map((n) => `<option>${esc(n)}</option>`).join("") : "<option value=\"\">还没有备份</option>"; }).catch(() => {});
  }

  document.addEventListener("click", async (e) => {
    const t = e.target;
    if (!t.closest?.("#mod-settings-ext")) return;
    try {
      if (t.id === "mod-api-add") editProvider(-1);
      if (t.dataset.apiEdit !== undefined) editProvider(Number(t.dataset.apiEdit));
      if (t.dataset.apiDel !== undefined && window.confirm("删除这个 API？")) { const list = ext.providers.filter((_, i) => i !== Number(t.dataset.apiDel)); await invoke("api_save", { providers: list, source: list.some((p) => p.id === ext.source) ? ext.source : "local" }); await load(); MOD.chatExt?.reload?.(); }
      if (t.id === "cf-test") { const s = await invoke("comfy_test", { url: $("#cf-url").value }); toast(`已连接 ComfyUI ${s?.system?.comfyui_version || ""} · ${(s?.devices || []).map((d) => d.name).join("、") || "设备未知"}`); }
      if (t.id === "cf-save") { await invoke("comfy_save_url", { url: $("#cf-url").value }); toast("ComfyUI 地址已保存"); await load(); MOD.mediaExt?.reload?.(); }
      if (t.id === "cf-import") { const name = window.prompt("给这个工作流起个名字（留空用文件名）", "") ?? null; if (name === null) return; const wf = await invoke("comfy_import", { name, text: null }); if (wf) { toast(`已导入：${wf.name}（识别为${{ image: "画图", video: "视频", lipsync: "对口型" }[wf.kind]}）`); await load(); MOD.mediaExt?.reload?.(); } }
      if (t.dataset.wfDel) { await invoke("comfy_remove", { id: t.dataset.wfDel }); await load(); MOD.mediaExt?.reload?.(); }
      if (t.id === "wu-test") { const models = await invoke("webui_test", { cfg: { url: $("#wu-url").value, auth: $("#wu-auth").value, model: $("#wu-model").value } }); $("#wu-models").innerHTML = models.map((m) => `<option value="${esc(m)}">`).join(""); toast(`已连接 WebUI，${models.length} 个模型`); }
      if (t.id === "wu-save") { await invoke("webui_save", { cfg: { url: $("#wu-url").value.trim(), auth: $("#wu-auth").value.trim(), model: $("#wu-model").value.trim() } }); toast("WebUI 设置已保存"); await load(); MOD.mediaExt?.reload?.(); }
      if (t.id === "mod-fullscreen") MOD.toggleFullscreen();
      if (t.id === "mod-about") about();
      if (t.id === "bk-now") { await backup(true); }
      if (t.id === "bk-export") { const sessions = await invoke("load_chat_sessions"); const p = await invoke("save_text_file", { name: `MOD-对话-${new Date().toISOString().slice(0, 10)}.json`, content: JSON.stringify(sessions, null, 2) }); if (p) toast(`已导出：${p}`); }
      if (t.id === "bk-restore") { const name = $("#bk-list").value; if (!name || !window.confirm(`用备份 ${name} 覆盖当前全部对话？`)) return; const text = await invoke("chats_restore", { name }); await invoke("save_chat_sessions", { sessions: JSON.parse(text) }); toast("已恢复，正在重新加载…"); setTimeout(() => location.reload(), 600); }
    } catch (err) { toast(MOD.err(err), "error"); }
  });
  document.addEventListener("change", async (e) => {
    const t = e.target;
    try {
      if (t.id === "mod-palette") MOD.setPalette(t.value);
      if (t.id === "mod-autostart") { await invoke("set_autostart", { enabled: t.checked }); toast(t.checked ? "已开启开机自启" : "已关闭开机自启"); }
      if (t.id === "mod-tray") { await invoke("set_close_to_tray", { enabled: t.checked }); ext.closeToTray = t.checked; }
      if (t.dataset?.wfKind) { await invoke("comfy_set_kind", { id: t.dataset.wfKind, kind: t.value }); MOD.mediaExt?.reload?.(); }
      if (t.id === "mod-mmproj-clear") { /* 占位 */ }
    } catch (err) { toast(MOD.err(err), "error"); t.checked = !t.checked; }
  });
  document.addEventListener("input", (e) => { if (e.target.id === "mod-zoom") { MOD.setZoom(e.target.value); $("#mod-zoom-v").textContent = `${Math.round(e.target.value * 100)}%`; } });

  async function backup(manual) {
    const day = new Date(Date.now() - new Date().getTimezoneOffset() * 60000).toISOString().slice(0, 10);
    if (!manual && store.get("lastBackup", "") === day) return;
    const sessions = await invoke("load_chat_sessions").catch(() => null);
    if (!sessions || (!sessions.length && !manual)) return;
    const path = await invoke("chats_backup", { json: JSON.stringify(sessions), day });
    store.set("lastBackup", day);
    if (manual) { toast(`已备份：${path}`); render(); }
  }

  function about() {
    MOD.modal("关于 MOD", `<div class="mod-about"><img src="./brand-mark.svg" alt="" width="72" height="72"><div><h2>MOD</h2><p>本地 AI 工作台：对话、Agent、知识库、MCP、技能、画图、视频、远程访问。</p><p class="muted tiny">版本 ${esc(window.ModAppVersion?.current || "1.0.0")} · MIT 开源 · <a href="https://github.com/sincalanon/MOD" target="_blank" rel="noopener noreferrer">GitHub</a></p><p class="muted tiny">第三方组件：llama.cpp、stable-diffusion.cpp（运行时下载）、KaTeX（MIT）、OpenCC / opencc-js（Apache-2.0 / MIT）。</p></div></div>`);
  }

  // 运行页：视觉投影 mmproj（多模态模型看图）
  function mmprojUi() {
    const card = $("#page-run .run-options-card");
    if (!card || $("#mod-mmproj")) return;
    const box = document.createElement("div"); box.id = "mod-mmproj"; box.className = "mod-stack";
    box.innerHTML = `<label>视觉投影文件 mmproj（可选，让模型能看图）</label><div class="input-with-button"><input id="mod-mmproj-path" class="mod-no-i18n" readonly placeholder="不加载"><button class="button secondary" type="button" id="mod-mmproj-pick">选择</button><button class="text-button" type="button" id="mod-mmproj-clear">清除</button></div><p class="muted tiny">Gemma、Qwen3.5/3.6、Devstral 等仓库里的 mmproj-*.gguf；需要和主模型配套。启动模型时生效。</p>`;
    card.append(box);
    $("#mod-mmproj-path").value = store.get("mmproj", "");
    $("#mod-mmproj-pick").onclick = async () => { const p = await invoke("pick_path", { folder: false, filters: ["gguf"] }).catch(() => null); if (p) { store.set("mmproj", p); $("#mod-mmproj-path").value = p; } };
    $("#mod-mmproj-clear").onclick = () => { store.set("mmproj", ""); $("#mod-mmproj-path").value = ""; };
  }

  window.addEventListener("hashchange", () => { if (location.hash === "#settings") load(); if (location.hash === "#run") mmprojUi(); });
  const init = () => { mmprojUi(); if (location.hash === "#settings") load(); setTimeout(() => backup(false), 5000); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init); else init();
})();
