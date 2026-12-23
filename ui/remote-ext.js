// MOD 远程访问：网页聊天 / OpenAI 兼容 API 网关，以及 Telegram 手机遥控。
(function () {
  "use strict";
  const MOD = window.MOD;
  const { invoke, esc, toast, store } = MOD;
  const $ = (s) => document.querySelector(s);
  const on = (sel, ev, fn) => { const el = $(sel); if (el) el.addEventListener(ev, fn); };

  // ------------------------------------------------------------ 网关
  let gw = null;
  function gwRender(status) {
    gw = status;
    const c = status.config;
    $("#gw-enabled").checked = c.enabled;
    $("#gw-host").value = c.host;
    $("#gw-port").value = c.port;
    $("#gw-token").value = c.token;
    const hosts = c.host === "127.0.0.1" ? ["127.0.0.1"] : (status.addresses.length ? status.addresses : ["电脑的局域网 IP"]);
    $("#gw-status").innerHTML = status.error ? `<p class="mod-error">${esc(status.error)}</p>`
      : status.running ? `<p><span class="tag green">运行中</span> 已处理 ${status.requests} 个请求</p>${hosts.map((h) => `<div class="mod-addr"><b>网页聊天</b> <code class="mod-no-i18n">http://${esc(h)}:${c.port}/</code></div><div class="mod-addr"><b>OpenAI API</b> <code class="mod-no-i18n">http://${esc(h)}:${c.port}/v1</code></div>`).join("")}<p class="muted tiny">API 请求头：<code class="mod-no-i18n">Authorization: Bearer 令牌</code>；模型名任意。手机浏览器打开网页聊天地址，输入令牌即可。</p>`
        : `<p class="muted">未开启</p>`;
  }
  async function gwLoad() { try { gwRender(await invoke("gateway_get")); } catch (e) { toast(MOD.err(e), "error"); } }
  on("#gw-save", "click", async () => {
    try {
      gwRender(await invoke("gateway_save", { config: { enabled: $("#gw-enabled").checked, host: $("#gw-host").value, port: Number($("#gw-port").value), token: $("#gw-token").value } }));
      toast(gw.error ? "保存了，但网关没有启动" : "远程访问设置已保存", gw.error ? "error" : "success");
    } catch (e) { toast(MOD.err(e), "error"); }
  });
  on("#gw-token-new", "click", async () => { $("#gw-token").value = await invoke("gateway_new_token"); toast("已生成新令牌，保存后生效"); });
  on("#gw-token-copy", "click", async () => { try { await navigator.clipboard.writeText($("#gw-token").value); toast("令牌已复制"); } catch { toast("复制失败", "error"); } });

  // ------------------------------------------------------------ Telegram 遥控
  const TG = { running: false, offset: 0, pending: null, busy: false };
  const tgCfg = () => ({ token: $("#tg-token").value.trim(), chat: Number($("#tg-chat").value.trim()), api: $("#tg-api").value.trim() });
  const tgLog = (line) => { const el = $("#tg-log"); if (!el) return; if (el.textContent === "未开始") el.textContent = ""; el.textContent += `${new Date().toLocaleTimeString()} ${line}\n`; if (el.textContent.length > 20000) el.textContent = el.textContent.slice(-15000); el.scrollTop = el.scrollHeight; };
  const tgSend = (text) => { const c = tgCfg(); return invoke("tg_send", { token: c.token, api: c.api || null, chatId: c.chat, text }); };
  function tgSave() { const c = tgCfg(); store.set("tg", { chat: $("#tg-chat").value.trim(), api: c.api }); store.set("tgToken", c.token); }
  function tgFill() { const c = store.get("tg", {}); $("#tg-chat").value = c.chat || ""; $("#tg-api").value = c.api || ""; $("#tg-token").value = store.get("tgToken", ""); }

  // 需要确认的操作发到手机上：回复 1 允许、0 拒绝（5 分钟没回复按拒绝）
  const phoneConfirm = (title, message) => new Promise((resolve) => {
    tgSend(`⚠ ${title}\n${message.slice(0, 1500)}\n\n回复 1 允许，0 拒绝`).catch(() => {});
    const timer = setTimeout(() => { TG.pending = null; resolve(false); }, 5 * 60 * 1000);
    TG.pending = (answer) => { clearTimeout(timer); TG.pending = null; resolve(answer); };
  });

  async function handle(text) {
    if (TG.pending && /^[01]$/.test(text.trim())) { TG.pending(text.trim() === "1"); return; }
    if (TG.busy) { await tgSend("电脑上还有一个任务在做，请稍等。").catch(() => {}); return; }
    TG.busy = true;
    try {
      if (text.startsWith("/agent")) {
        const task = text.replace(/^\/agent\s*/, "").trim();
        if (!task) { await tgSend("用法：/agent 任务描述"); return; }
        location.hash = "#agent";
        await new Promise((r) => setTimeout(r, 400));
        const input = $("#agent-input");
        if (!input) throw new Error("Agent 页不可用");
        input.value = task;
        input.dispatchEvent(new Event("input", { bubbles: true }));
        $("#agent-form")?.requestSubmit();
        tgLog(`Agent 任务：${task}`);
        await tgSend("已在电脑上的 Agent 页开始执行这个任务；需要确认的操作会在电脑上弹出。");
        return;
      }
      if (text === "/start" || text === "/help") { await tgSend("直接发问题：电脑上的模型回答（可用知识库、联网、技能、MCP 工具，需要确认的操作会问你）。\n/agent 任务 —— 交给电脑上的 Agent 页执行。"); return; }
      tgLog(`收到：${text.slice(0, 80)}`);
      await tgSend("收到，正在处理…").catch(() => {});
      const answer = await MOD.chatExt.runOnce(text, phoneConfirm);
      await tgSend(answer || "（模型没有返回内容）");
      tgLog("已回复");
    } catch (e) {
      tgLog(`出错：${MOD.err(e)}`);
      await tgSend(`出错了：${MOD.err(e)}`).catch(() => {});
    } finally { TG.busy = false; }
  }

  async function loop() {
    while (TG.running) {
      const c = tgCfg();
      try {
        const updates = await invoke("tg_updates", { token: c.token, api: c.api || null, offset: TG.offset, wait: 25 });
        for (const u of updates) {
          TG.offset = Math.max(TG.offset, u.updateId + 1);
          if (u.chatId !== c.chat) { tgLog(`忽略来自 ${u.chatId} 的消息`); continue; }
          if (u.text) handle(u.text);
        }
      } catch (e) {
        tgLog(`连接 Telegram 失败：${MOD.err(e)}，10 秒后重试`);
        await new Promise((r) => setTimeout(r, 10000));
      }
    }
  }
  on("#tg-toggle", "click", async () => {
    if (TG.running) { TG.running = false; $("#tg-toggle").textContent = "开始遥控"; tgLog("已停止"); return; }
    const c = tgCfg();
    if (!c.token || !c.chat) { toast("请先填写机器人 Token 和 Chat ID", "error"); return; }
    tgSave();
    // 跳过之前积压的消息
    try { const old = await invoke("tg_updates", { token: c.token, api: c.api || null, offset: 0, wait: 0 }); TG.offset = old.reduce((m, u) => Math.max(m, u.updateId + 1), 0); } catch (e) { toast(MOD.err(e), "error"); return; }
    TG.running = true; $("#tg-toggle").textContent = "停止遥控"; tgLog("开始监听手机消息"); loop();
  });
  on("#tg-detect", "click", async () => {
    const c = tgCfg();
    try {
      const updates = await invoke("tg_updates", { token: c.token, api: c.api || null, offset: 0, wait: 0 });
      const last = updates.filter((u) => u.chatId).pop();
      if (!last) { toast("没有收到消息：先在 Telegram 里给你的机器人发一句话", "error"); return; }
      $("#tg-chat").value = String(last.chatId); tgSave(); toast(`Chat ID：${last.chatId}`);
    } catch (e) { toast(MOD.err(e), "error"); }
  });
  on("#tg-test", "click", async () => { tgSave(); try { await tgSend("MOD 已连接，这是一条测试消息。"); toast("测试消息已发送"); } catch (e) { toast(MOD.err(e), "error"); } });

  window.addEventListener("hashchange", () => { if (location.hash === "#remote") gwLoad(); });
  const init = () => { tgFill(); if (location.hash === "#remote") gwLoad(); };
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init); else init();
})();
