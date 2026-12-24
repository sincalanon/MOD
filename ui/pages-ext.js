// MOD 新页面：知识库、扩展（MCP / 技能）、转换与量化 + 精选模型、Agent 页的角色 / 技能 / 模板。
(function () {
  "use strict";
  const MOD = window.MOD;
  const { invoke, esc, toast, store } = MOD;
  const $ = (s, r = document) => r.querySelector(s);
  const on = (sel, ev, fn) => { const el = $(sel); if (el) el.addEventListener(ev, fn); };
  const busy = async (btn, text, fn) => { const old = btn?.textContent; if (btn) { btn.disabled = true; btn.textContent = text; } try { return await fn(); } catch (e) { toast(MOD.err(e), "error"); return undefined; } finally { if (btn) { btn.disabled = false; btn.textContent = old; } } };
  const report = (r) => { if (!r) return; const msg = `已导入 ${r.added.length} 个文件${r.skipped.length ? `，跳过 ${r.skipped.length} 个` : ""}`; toast(msg, r.added.length ? "success" : "error"); if (r.skipped.length) MOD.modal("部分文件没有导入", `<ul>${r.skipped.map((s) => `<li>${esc(s)}</li>`).join("")}</ul>`); };

  // ================================================================ 知识库
  const KB = { list: [], ext: null };
  async function kbLoad() {
    KB.list = await invoke("kb_list").catch(() => []);
    KB.ext = await invoke("ext_settings").catch(() => null);
    kbRender();
    kbEmbedRender();
  }
  function kbRender() {
    const box = $("#kb-list");
    if (!box) return;
    if (!KB.list.length) { box.innerHTML = `<div class="empty-state">还没有知识库。点右上角「新建知识库」，再把文档加进去。</div>`; return; }
    box.innerHTML = KB.list.map((k) => `<article class="mod-kb" data-kb-id="${esc(k.id)}">
      <div class="between"><div><b>${esc(k.name)}</b> <small class="muted">${k.files.length} 个文件 · ${k.files.reduce((a, f) => a + f.chunks, 0)} 段</small></div>
      <div class="mod-row"><button class="text-button" data-kb-act="add" type="button">＋ 文件</button><button class="text-button" data-kb-act="folder" type="button">＋ 文件夹</button><button class="text-button" data-kb-act="refresh" type="button">重新导入</button><button class="text-button" data-kb-act="rename" type="button">改名</button><button class="text-button danger" data-kb-act="delete" type="button">删除</button></div></div>
      ${k.files.length ? `<ul class="mod-files">${k.files.map((f) => `<li><span title="${esc(f.path)}">${esc(f.name)}</span><small class="muted">${f.chunks} 段 · ${f.chars} 字${f.embedded ? " · 已向量化" : ""}</small><button class="text-button" data-kb-rm="${esc(f.id)}" type="button">移除</button></li>`).join("")}</ul>` : `<p class="muted tiny">还没有文件。也可以把文件拖到这里。</p>`}
    </article>`).join("");
  }
  function kbEmbedRender() {
    const kb = KB.ext?.kb || {};
    const mode = kb.mode || "none";
    if (!$("#kb-embed-mode")) return;
    $("#kb-embed-mode").value = mode;
    $("#kb-embed-path").value = kb.embedModelPath || "";
    $("#kb-embed-provider").innerHTML = (KB.ext?.providers || []).map((p) => `<option value="${esc(p.id)}">${esc(p.name)}</option>`).join("") || `<option value="">（先在设置里添加第三方 API）</option>`;
    $("#kb-embed-provider").value = kb.apiProvider || "";
    $("#kb-embed-model").value = kb.apiModel || "";
    $("#kb-embed-local").hidden = mode !== "local";
    $("#kb-embed-api").hidden = mode !== "api";
    invoke("kb_embed_status").then((s) => { $("#kb-embed-state").textContent = s.running ? `运行中：${s.model}` : "未运行"; }).catch(() => {});
  }
  on("#kb-embed-mode", "change", () => { KB.ext = KB.ext || {}; KB.ext.kb = { ...(KB.ext.kb || {}), mode: $("#kb-embed-mode").value }; kbEmbedRender(); });
  on("#kb-embed-pick", "click", async () => { const p = await invoke("kb_pick_embed_model").catch(() => null); if (p) $("#kb-embed-path").value = p; });
  on("#kb-embed-save", "click", (e) => busy(e.target, "保存中…", async () => {
    await invoke("kb_settings_save", { settings: { mode: $("#kb-embed-mode").value, embedModelPath: $("#kb-embed-path").value, apiProvider: $("#kb-embed-provider").value, apiModel: $("#kb-embed-model").value.trim() } });
    toast("检索方式已保存"); await kbLoad();
  }));
  on("#kb-embed-start", "click", (e) => busy(e.target, "启动中…", async () => {
    await invoke("kb_settings_save", { settings: { mode: "local", embedModelPath: $("#kb-embed-path").value, apiProvider: $("#kb-embed-provider").value, apiModel: $("#kb-embed-model").value.trim() } });
    await invoke("kb_embed_start"); toast("嵌入服务已启动"); await kbLoad();
  }));
  on("#kb-embed-stop", "click", async () => { await invoke("kb_embed_stop").catch(() => {}); kbEmbedRender(); });
  on("#kb-new", "click", async () => {
    const m = MOD.modal("新建知识库", `<label>名字<input class="input" id="kb-new-name" maxlength="60" placeholder="例如：产品手册"></label><div class="mod-row end"><button class="button primary" id="kb-new-ok" type="button">创建</button></div>`);
    m.el.querySelector("#kb-new-name").focus();
    m.el.querySelector("#kb-new-ok").onclick = async () => { try { await invoke("kb_create", { name: m.el.querySelector("#kb-new-name").value }); m.close(); await kbLoad(); MOD.chatExt?.reload?.(); } catch (e) { toast(MOD.err(e), "error"); } };
  });
  on("#kb-list", "click", async (e) => {
    const card = e.target.closest("[data-kb-id]");
    if (!card) return;
    const id = card.dataset.kbId;
    const kb = KB.list.find((k) => k.id === id);
    const rm = e.target.closest("[data-kb-rm]");
    if (rm) { await invoke("kb_remove_file", { id, fileId: rm.dataset.kbRm }).catch((err) => toast(MOD.err(err), "error")); return kbLoad(); }
    const act = e.target.closest("[data-kb-act]")?.dataset.kbAct;
    if (!act) return;
    if (act === "add" || act === "folder") { await busy(e.target, "导入中…", async () => report(await invoke("kb_pick", { id, folder: act === "folder" }))); await kbLoad(); MOD.chatExt?.reload?.(); }
    if (act === "refresh") { await busy(e.target, "导入中…", async () => report(await invoke("kb_refresh", { id }))); await kbLoad(); }
    if (act === "rename") { const name = window.prompt("新的名字", kb?.name || ""); if (name) { await invoke("kb_rename", { id, name }).catch((err) => toast(MOD.err(err), "error")); await kbLoad(); } }
    if (act === "delete" && window.confirm(`删除知识库「${kb?.name}」？（原文件不会被删除）`)) { await invoke("kb_delete", { id }).catch((err) => toast(MOD.err(err), "error")); await kbLoad(); MOD.chatExt?.reload?.(); }
  });
  on("#kb-test-run", "click", (e) => busy(e.target, "检索中…", async () => {
    const q = $("#kb-test-query").value.trim();
    if (!q) return;
    const hits = await invoke("kb_search", { ids: KB.list.map((k) => k.id), query: q, k: 6 });
    $("#kb-test-result").innerHTML = hits.length ? hits.map((h, i) => `<div class="mod-kb-hit"><b>[${i + 1}] ${esc(h.name)}</b> <small class="muted">${esc(h.kbName)} · 相关度 ${h.score.toFixed(2)}</small><p>${esc(h.text.slice(0, 500))}</p></div>`).join("") : `<p class="muted">没有检索到相关段落</p>`;
  }));
  // 拖文件到知识库卡片（Tauri 提供文件路径）
  MOD.listen("tauri://drag-drop", async (event) => {
    if (location.hash !== "#kb") return;
    const paths = event.payload?.paths || [];
    const id = KB.list[0]?.id;
    if (!paths.length || !id) return;
    const target = document.elementFromPoint(event.payload.position?.x || 0, event.payload.position?.y || 0)?.closest("[data-kb-id]")?.dataset.kbId || id;
    report(await invoke("kb_add", { id: target, paths }).catch((err) => { toast(MOD.err(err), "error"); return null; }));
    kbLoad();
  });

  // ================================================================ 扩展：MCP 与技能
  async function mcpLoad() {
    const [status, json] = await Promise.all([invoke("mcp_status").catch(() => []), invoke("mcp_config").catch(() => "{}")]);
    $("#mcp-json").value = json;
    mcpRender(status);
  }
  function mcpRender(status) {
    $("#mcp-status").innerHTML = status.length ? status.map((s) => `<div class="mod-list-row"><div><b>${esc(s.name)}</b> <span class="tag ${s.connected ? "green" : s.enabled ? "red" : ""}">${s.connected ? "已连接" : s.enabled ? "未连接" : "已停用"}</span> <small class="muted">${esc(s.transport)}</small>
      ${s.error ? `<p class="mod-error tiny">${esc(s.error)}</p>` : ""}${s.tools.length ? `<p class="muted tiny">${s.tools.length} 个工具：${esc(s.tools.map((t) => t.name).join("、").slice(0, 300))}</p>` : ""}</div>
      <div class="mod-row"><button class="text-button" data-mcp-toggle="${esc(s.name)}" type="button">${s.enabled ? "停用" : "启用"}</button><button class="text-button danger" data-mcp-del="${esc(s.name)}" type="button">删除</button></div></div>`).join("") : `<div class="empty-state">还没有 MCP 服务。可以添加本地程序（如 <code>npx -y @modelcontextprotocol/server-filesystem 文件夹</code>）或远程地址。</div>`;
  }
  async function mcpSave(obj) {
    const status = await invoke("mcp_save_config", { text: JSON.stringify(obj) });
    toast("MCP 配置已保存"); $("#mcp-json").value = JSON.stringify(obj, null, 2); mcpRender(status);
  }
  const mcpObj = () => { try { const v = JSON.parse($("#mcp-json").value || "{}"); return v.mcpServers ? v : { mcpServers: v }; } catch { return { mcpServers: {} }; } };
  on("#mcp-save", "click", (e) => busy(e.target, "连接中…", async () => { const status = await invoke("mcp_save_config", { text: $("#mcp-json").value }); mcpRender(status); toast("MCP 配置已保存"); }));
  on("#mcp-restart", "click", (e) => busy(e.target, "连接中…", async () => mcpRender(await invoke("mcp_restart"))));
  on("#mcp-add-stdio", "click", () => {
    const m = MOD.modal("添加本地 MCP 程序", `<label>名字<input class="input" id="m-name" placeholder="filesystem"></label><label>命令<input class="input" id="m-cmd" placeholder="npx / uvx / python / 程序完整路径"></label><label>参数（每行一个）<textarea id="m-args" rows="4" placeholder="-y\n@modelcontextprotocol/server-filesystem\nD:\\Docs"></textarea></label><label>环境变量（每行 KEY=VALUE，可选）<textarea id="m-env" rows="2"></textarea></label><div class="mod-row end"><button class="button primary" id="m-ok" type="button">添加并连接</button></div>`);
    m.el.querySelector("#m-ok").onclick = () => busy(m.el.querySelector("#m-ok"), "连接中…", async () => {
      const name = m.el.querySelector("#m-name").value.trim(); const command = m.el.querySelector("#m-cmd").value.trim();
      if (!name || !command) throw new Error("名字和命令都要填");
      const env = Object.fromEntries(m.el.querySelector("#m-env").value.split("\n").map((l) => l.trim()).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
      const obj = mcpObj(); obj.mcpServers[name] = { command, args: m.el.querySelector("#m-args").value.split("\n").map((a) => a.trim()).filter(Boolean), ...(Object.keys(env).length ? { env } : {}) };
      await mcpSave(obj); m.close();
    });
  });
  on("#mcp-add-http", "click", () => {
    const m = MOD.modal("添加远程 MCP 服务", `<label>名字<input class="input" id="m-name" placeholder="my-server"></label><label>地址<input class="input" id="m-url" placeholder="https://example.com/mcp 或 http://127.0.0.1:3000/sse"></label><label>请求头（每行 Name: Value，可选，例如 Authorization: Bearer xxx）<textarea id="m-headers" rows="2"></textarea></label><div class="mod-row end"><button class="button primary" id="m-ok" type="button">添加并连接</button></div>`);
    m.el.querySelector("#m-ok").onclick = () => busy(m.el.querySelector("#m-ok"), "连接中…", async () => {
      const name = m.el.querySelector("#m-name").value.trim(); const url = m.el.querySelector("#m-url").value.trim();
      if (!name || !url) throw new Error("名字和地址都要填");
      const headers = Object.fromEntries(m.el.querySelector("#m-headers").value.split("\n").map((l) => l.trim()).filter((l) => l.includes(":")).map((l) => [l.slice(0, l.indexOf(":")).trim(), l.slice(l.indexOf(":") + 1).trim()]));
      const obj = mcpObj(); obj.mcpServers[name] = { url, ...(Object.keys(headers).length ? { headers } : {}) };
      await mcpSave(obj); m.close();
    });
  });
  on("#mcp-status", "click", async (e) => {
    const t = e.target.closest("[data-mcp-toggle]"); const d = e.target.closest("[data-mcp-del]");
    const obj = mcpObj();
    if (t) { const s = obj.mcpServers[t.dataset.mcpToggle]; if (s) { s.disabled = !s.disabled; if (!s.disabled) delete s.disabled; await busy(t, "…", () => mcpSave(obj)); } }
    if (d && window.confirm(`删除 MCP 服务「${d.dataset.mcpDel}」？`)) { delete obj.mcpServers[d.dataset.mcpDel]; await busy(d, "…", () => mcpSave(obj)); }
  });

  async function skillsLoad() {
    const list = await invoke("skills_list").catch(() => []);
    $("#skills-list").innerHTML = list.length ? list.map((s) => `<div class="mod-list-row"><div><b>${esc(s.name)}</b> ${s.enabled ? "" : '<span class="tag">已停用</span>'}<p class="muted tiny">${esc(s.description)}</p><small class="muted">${s.files.length} 个文件${s.source ? ` · 来源 ${esc(s.source.slice(0, 80))}` : ""}</small></div><div class="mod-row"><button class="text-button" data-skill-view="${esc(s.name)}" type="button">查看</button><button class="text-button" data-skill-toggle="${esc(s.id)}" data-enabled="${s.enabled}" type="button">${s.enabled ? "停用" : "启用"}</button><button class="text-button danger" data-skill-del="${esc(s.id)}" type="button">删除</button></div></div>`).join("") : `<div class="empty-state">还没有技能。可以从 GitHub（例如 anthropics/skills）、本地文件夹或 zip 导入，每个技能是一个带 SKILL.md 的文件夹。</div>`;
  }
  on("#skills-import-dir", "click", (e) => busy(e.target, "导入中…", async () => { const ids = await invoke("skills_import_pick", { zip: false }); if (ids.length) toast(`已导入 ${ids.length} 个技能`); skillsLoad(); }));
  on("#skills-import-zip", "click", (e) => busy(e.target, "导入中…", async () => { const ids = await invoke("skills_import_pick", { zip: true }); if (ids.length) toast(`已导入 ${ids.length} 个技能`); skillsLoad(); }));
  on("#skills-import-url", "click", (e) => busy(e.target, "下载中…", async () => { const ids = await invoke("skills_import_url", { url: $("#skills-url").value.trim() }); toast(`已导入 ${ids.length} 个技能`); $("#skills-url").value = ""; skillsLoad(); }));
  on("#skills-open-dir", "click", async () => { try { await invoke("open_path", { path: await invoke("skills_dir") }); } catch (err) { toast(MOD.err(err), "error"); } });
  on("#skills-list", "click", async (e) => {
    const v = e.target.closest("[data-skill-view]"); const t = e.target.closest("[data-skill-toggle]"); const d = e.target.closest("[data-skill-del]");
    if (v) { const body = await invoke("skill_read", { name: v.dataset.skillView }).catch((err) => MOD.err(err)); MOD.modal(v.dataset.skillView, `<div class="mod-md">${MOD.renderMarkdown(body)}</div>`, { wide: true }); }
    if (t) { await invoke("skills_set_enabled", { id: t.dataset.skillToggle, enabled: t.dataset.enabled !== "true" }).catch((err) => toast(MOD.err(err), "error")); skillsLoad(); }
    if (d && window.confirm("删除这个技能？")) { await invoke("skills_delete", { id: d.dataset.skillDel }).catch((err) => toast(MOD.err(err), "error")); skillsLoad(); }
  });
  document.addEventListener("click", (e) => {
    const tab = e.target.closest("[data-ext-tab]");
    if (!tab) return;
    document.querySelectorAll("[data-ext-tab]").forEach((b) => b.classList.toggle("active", b === tab));
    $("#ext-mcp").hidden = tab.dataset.extTab !== "mcp";
    $("#ext-skills").hidden = tab.dataset.extTab !== "skills";
  });

  // ================================================================ 转换 / 量化 / 精选模型
  const CV = { catalog: [], memGb: 0 };
  async function toolsLoad() {
    const st = await invoke("convert_status").catch(() => null);
    if (st) {
      if (!$("#q-type").options.length) { $("#q-type").innerHTML = st.quantTypes.map((t) => `<option ${t === "Q4_K_M" ? "selected" : ""}>${t}</option>`).join(""); $("#c-type").innerHTML = st.convertTypes.map((t) => `<option ${t === "f16" ? "selected" : ""}>${t}</option>`).join(""); }
      $("#q-tool").textContent = st.quantize ? `量化程序：${st.quantize}` : "没找到 llama-quantize：请先在「概览」安装对话引擎。";
      $("#c-python").textContent = st.python ? `Python：${st.python.version}（${st.python.command}）` : "没有找到 Python 3：请先安装 Python 3.10+，安装时勾选 Add to PATH。";
      $("#conv-cancel").hidden = !st.busy;
    }
    if (!CV.catalog.length) CV.catalog = await invoke("model_catalog").catch(() => []);
    try { const hw = await invoke("hardware_snapshot"); CV.memGb = Math.max((hw?.gpuMemoryBytes || 0), (hw?.totalMemoryBytes || 0) * 0.75) / 1073741824; } catch { CV.memGb = 0; }
    catRender();
  }
  function catRender() {
    const f = $("#cat-filter")?.value || "";
    const list = CV.catalog.filter((m) => !f || (f === "fit" ? (CV.memGb ? m.minMemGb <= CV.memGb : true) && !m.tags.includes("embedding") : m.tags.includes(f)));
    $("#cat-list").innerHTML = list.map((m) => `<article class="mod-cat ${CV.memGb && m.minMemGb > CV.memGb ? "too-big" : ""}"><div class="between"><b>${esc(m.name)}</b><span class="tag">${esc(m.family)}</span></div><p>${esc(m.desc)}</p><small class="muted">${m.quant} 约 ${m.sizeGb} GB · 需要约 ${m.minMemGb} GB 内存/显存${m.vision ? " · 能看图（带 mmproj）" : ""}</small><div class="mod-tags">${m.tags.map((t) => `<span>${esc(t)}</span>`).join("")}</div><div class="mod-row"><button class="button secondary sm" data-cat-dl="${esc(m.repo)}" data-quant="${esc(m.quant)}" type="button">查看文件并下载</button><a class="text-link tiny" href="https://huggingface.co/${esc(m.repo)}" target="_blank" rel="noopener noreferrer">模型主页 ↗</a></div></article>`).join("") || `<p class="muted">没有符合条件的模型</p>`;
  }
  on("#cat-filter", "change", catRender);
  on("#cat-list", "click", (e) => {
    const b = e.target.closest("[data-cat-dl]");
    if (!b) return;
    // 交给模型页的 Hugging Face 文件列表（实时读取文件、大小和 SHA-256）
    if (MOD.app?.openRepo) MOD.app.openRepo(b.dataset.catDl); else location.hash = "#models";
    toast(`推荐下载文件名含 ${b.dataset.quant} 的 GGUF${b.dataset.catDl.toLowerCase().includes("embed") ? "" : "；能看图的模型再下载一个 mmproj 文件，并在运行页选择它"}`);
  });
  const log = (line) => { const el = $("#conv-log"); if (!el) return; if (el.textContent === "还没有任务") el.textContent = ""; el.textContent += `${line}\n`; if (el.textContent.length > 60000) el.textContent = el.textContent.slice(-40000); el.scrollTop = el.scrollHeight; };
  MOD.listen("convert-log", (e) => log(String(e.payload)));
  MOD.listen("convert-done", (e) => { const p = e.payload || {}; log(p.ok ? `✔ 完成：${p.path}` : `✘ 失败：${p.error}`); toast(p.ok ? "转换 / 量化完成，可以在模型页导入这个 GGUF" : "任务失败，详见输出", p.ok ? "success" : "error"); $("#conv-cancel").hidden = true; });
  on("#q-pick", "click", async () => { const p = await invoke("pick_path", { folder: false, filters: ["gguf"] }).catch(() => null); if (p) $("#q-input").value = p; });
  on("#c-pick", "click", async () => { const p = await invoke("pick_path", { folder: true }).catch(() => null); if (p) $("#c-dir").value = p; });
  on("#q-start", "click", (e) => busy(e.target, "启动中…", async () => { if (!$("#q-input").value) throw new Error("先选择要量化的 GGUF"); $("#conv-log").textContent = ""; const out = await invoke("quantize_start", { input: $("#q-input").value, kind: $("#q-type").value, output: null }); log(`输出到：${out}`); $("#conv-cancel").hidden = false; }));
  on("#c-start", "click", (e) => busy(e.target, "启动中…", async () => { if (!$("#c-dir").value) throw new Error("先选择模型文件夹"); $("#conv-log").textContent = ""; const out = await invoke("convert_start", { modelDir: $("#c-dir").value, outtype: $("#c-type").value, outfile: null, installDeps: $("#c-deps").checked }); log(`输出到：${out}`); $("#conv-cancel").hidden = false; }));
  on("#conv-cancel", "click", () => invoke("convert_cancel").catch(() => {}));

  // ================================================================ Agent 页：角色 / 技能 / 模板
  async function agentBar() {
    const footer = document.querySelector("#page-agent .agent-compose-footer");
    const host = footer || document.querySelector("#page-agent .agent-workbench");
    if (!host || document.getElementById("mod-agent-bar")) return;
    const bar = document.createElement("div"); bar.id = "mod-agent-bar"; bar.className = "mod-agent-bar";
    const roles = window.ModPresets?.ROLES || [];
    bar.innerHTML = `<label>${footer ? "" : "角色 "}<select title="角色" id="mod-agent-role">${roles.map((r) => `<option value="${esc(r.id)}">${esc(r.name)}</option>`).join("")}</select></label>
      <details class="mod-pop"><summary class="chat-tool-button" id="mod-agent-skills-btn">技能</summary><div class="mod-pop-panel" id="mod-agent-skills"></div></details>
      <details class="mod-pop"><summary class="chat-tool-button">场景模板</summary><div class="mod-pop-panel">${(window.ModPresets?.AGENT_TEMPLATES || []).map((t) => `<button class="mod-tpl" type="button" data-tpl="${esc(t.id)}">${esc(t.icon)} ${esc(t.name)}</button>`).join("")}</div></details>`;
    if (footer) footer.insertBefore(bar, footer.querySelector(".agent-safety-copy") || footer.querySelector(".agent-send")); else host.prepend(bar);
    $("#mod-agent-role").value = MOD.agentExtra.role;
    $("#mod-agent-role").onchange = (e) => { MOD.agentExtra.role = e.target.value; store.set("agentRole", e.target.value); };
    bar.addEventListener("click", (e) => {
      const tpl = e.target.closest("[data-tpl]");
      if (!tpl) return;
      const t = window.ModPresets.AGENT_TEMPLATES.find((x) => x.id === tpl.dataset.tpl);
      const input = $("#agent-input"); if (input && t) { input.value = t.task; input.focus(); input.dispatchEvent(new Event("input", { bubbles: true })); }
      tpl.closest("details").open = false;
    });
    bar.addEventListener("toggle", async (e) => {
      if (!e.target.open || !e.target.querySelector("#mod-agent-skills")) return;
      const list = (await invoke("skills_list").catch(() => [])).filter((s) => s.enabled);
      const chosen = new Set(MOD.agentExtra.skills.map((s) => s.name));
      $("#mod-agent-skills").innerHTML = list.length ? list.map((s) => `<label><input type="checkbox" data-agent-skill="${esc(s.name)}" ${chosen.has(s.name) ? "checked" : ""}> ${esc(s.name)}<small>${esc(s.description.slice(0, 80))}</small></label>`).join("") + `<small>选中的技能说明会加入 Agent 的系统提示。</small>` : `<p class="muted">还没有启用的技能。</p><a href="#extensions">导入技能 →</a>`;
    }, true);
    bar.addEventListener("change", async (e) => {
      const cb = e.target.closest("[data-agent-skill]");
      if (!cb) return;
      const name = cb.dataset.agentSkill;
      MOD.agentExtra.skills = MOD.agentExtra.skills.filter((s) => s.name !== name);
      if (cb.checked) { try { MOD.agentExtra.skills.push({ name, body: await invoke("skill_read", { name }) }); } catch (err) { toast(MOD.err(err), "error"); cb.checked = false; } }
      $("#mod-agent-skills-btn").textContent = MOD.agentExtra.skills.length ? `技能 · ${MOD.agentExtra.skills.length}` : "技能";
    });
  }

  const onPage = () => {
    const page = location.hash.slice(1);
    if (page === "kb") kbLoad();
    if (page === "extensions") { mcpLoad(); skillsLoad(); }
    if (page === "tools") toolsLoad();
    if (page === "agent") agentBar();
  };
  window.addEventListener("hashchange", onPage);
  const init = () => { agentBar(); onPage(); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init); else init();
})();
