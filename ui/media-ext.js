// MOD 画图 / 视频扩展：图生图、改图参考图、图生视频（首帧 / 尾帧）、帧数和种子；
// 以及外部后端：ComfyUI 工作流（画图、视频、对口型）和 Stable Diffusion WebUI（A1111 / Forge）。
(function () {
  "use strict";
  const MOD = window.MOD;
  const { invoke, esc, toast } = MOD;
  const $ = (s, r = document) => r.querySelector(s);
  const M = { comfy: { url: "", workflows: [], webui: {} }, image: { init: "", refs: [] }, video: { init: "", end: "", audio: "" } };

  async function loadComfy() { M.comfy = await invoke("comfy_state").catch(() => M.comfy); renderBackends(); }

  const pickImage = () => invoke("pick_path", { folder: false, filters: ["png", "jpg", "jpeg", "webp", "bmp"] }).catch(() => null);
  const thumb = (path) => path ? `<span class="mod-file-chip mod-no-i18n" title="${esc(path)}">${esc(path.split(/[\\/]/).pop())}</span>` : `<span class="muted tiny">未选择</span>`;

  function backendSelect(kind) {
    const wfs = (M.comfy.workflows || []).filter((w) => (kind === "image" ? w.kind === "image" : w.kind !== "image"));
    const opts = [`<option value="local">本机 stable-diffusion.cpp</option>`];
    wfs.forEach((w) => opts.push(`<option value="comfy:${esc(w.id)}">ComfyUI · ${esc(w.name)}${w.kind === "lipsync" ? "（对口型）" : ""}</option>`));
    if (kind === "image" && M.comfy.webui?.url) opts.push(`<option value="webui">Stable Diffusion WebUI${M.comfy.webui.model ? ` · ${esc(M.comfy.webui.model)}` : ""}</option>`);
    return opts.join("");
  }

  function renderBackends() {
    for (const kind of ["image", "video"]) {
      const form = kind === "image" ? $(".image-generation-form") : $("#page-video .video-generation-form");
      if (!form) continue;
      let box = $(`#mod-${kind}-ext`);
      if (!box) {
        box = document.createElement("div"); box.id = `mod-${kind}-ext`; box.className = "mod-media-ext";
        const anchor = kind === "image" ? $("#image-model-select")?.previousElementSibling : form.querySelector(".video-form-section");
        if (anchor) anchor.before(box); else form.prepend(box);
      }
      const prev = $(`#mod-${kind}-backend`)?.value || "local";
      box.innerHTML = kind === "image" ? `
        <label for="mod-image-backend">生成方式</label><select id="mod-image-backend">${backendSelect("image")}</select>
        <details class="mod-details" id="mod-image-refs"><summary>参考图（图生图 / 改图）</summary>
          <div class="mod-row"><button class="button secondary sm" type="button" data-media="image-init">起始图（图生图）</button>${thumb(M.image.init)}${M.image.init ? '<button class="text-button" type="button" data-media="image-init-clear">清除</button>' : ""}</div>
          <label>重绘强度 <b id="mod-strength-v">0.75</b><input type="range" id="mod-strength" min="0.1" max="1" step="0.05" value="0.75"></label>
          <div class="mod-row"><button class="button secondary sm" type="button" data-media="image-ref">＋ 改图参考图</button>${M.image.refs.map((r, i) => `${thumb(r)}<button class="text-button" type="button" data-ref-rm="${i}">×</button>`).join("")}</div>
          <p class="muted tiny">改图模型（Qwen-Image-Edit、FLUX.1 Kontext、FLUX.2 等）用参考图；普通模型用起始图做图生图。</p>
        </details>
        <label>随机种子 <input type="number" id="mod-image-seed" placeholder="留空随机" min="-1"></label>
        <a class="text-link tiny" href="#settings" data-goto="external">设置 ComfyUI / WebUI 连接 →</a>` : `
        <label for="mod-video-backend">生成方式</label><select id="mod-video-backend">${backendSelect("video")}</select>
        <div class="mod-row wrap"><button class="button secondary sm" type="button" data-media="video-init">首帧图（图生视频）</button>${thumb(M.video.init)}${M.video.init ? '<button class="text-button" type="button" data-media="video-init-clear">清除</button>' : ""}
          <button class="button secondary sm" type="button" data-media="video-end">尾帧图（可选）</button>${thumb(M.video.end)}${M.video.end ? '<button class="text-button" type="button" data-media="video-end-clear">清除</button>' : ""}</div>
        <div class="mod-row wrap" id="mod-audio-row"><button class="button secondary sm" type="button" data-media="video-audio">音频 / 歌曲（对口型）</button>${thumb(M.video.audio)}</div>
        <div class="mod-row wrap"><label>帧数<select id="mod-video-frames"><option>17</option><option selected>33</option><option>49</option><option>81</option></select></label><label>随机种子<input type="number" id="mod-video-seed" placeholder="留空随机" min="-1"></label></div>
        <p class="muted tiny">本机图生视频需要 Wan I2V / TI2V 模型（如 Wan2.2 TI2V 5B）；对口型（InfiniteTalk 等）和其他 PyTorch 视频模型请导入对应的 ComfyUI 工作流使用。</p>`;
      const sel = $(`#mod-${kind}-backend`);
      sel.value = [...sel.options].some((o) => o.value === prev) ? prev : "local";
      sel.onchange = () => applyBackendUi(kind);
      applyBackendUi(kind);
    }
  }

  function applyBackendUi(kind) {
    const v = $(`#mod-${kind}-backend`)?.value || "local";
    const local = v === "local";
    const form = kind === "image" ? $(".image-generation-form") : $("#page-video .video-generation-form");
    // 外部后端不需要本机模型组件选择
    const localOnly = kind === "image" ? ["#image-model-select", "label[for=image-model-select]", ".image-extra-fields"] : ["#video-components-heading", "#video-model-select"];
    localOnly.forEach((s) => { const el = form?.querySelector(s); const target = s === "#video-model-select" ? el?.closest(".video-form-section") : el; if (target) target.hidden = !local; });
    const audioRow = $("#mod-audio-row");
    if (audioRow) audioRow.hidden = !(v.startsWith("comfy:") && (M.comfy.workflows.find((w) => `comfy:${w.id}` === v)?.kind === "lipsync"));
  }

  document.addEventListener("input", (e) => { if (e.target.id === "mod-strength") $("#mod-strength-v").textContent = e.target.value; });
  document.addEventListener("click", async (e) => {
    const goto = e.target.closest("[data-goto=external]");
    if (goto) setTimeout(() => document.getElementById("mod-external-card")?.scrollIntoView({ behavior: "smooth" }), 200);
    const rm = e.target.closest("[data-ref-rm]");
    if (rm) { M.image.refs.splice(Number(rm.dataset.refRm), 1); renderBackends(); return; }
    const act = e.target.closest("[data-media]")?.dataset.media;
    if (!act) return;
    if (act === "image-init") { const p = await pickImage(); if (p) M.image.init = p; }
    if (act === "image-init-clear") M.image.init = "";
    if (act === "image-ref") { const p = await pickImage(); if (p && M.image.refs.length < 4) M.image.refs.push(p); }
    if (act === "video-init") { const p = await pickImage(); if (p) M.video.init = p; }
    if (act === "video-init-clear") M.video.init = "";
    if (act === "video-end") { const p = await pickImage(); if (p) M.video.end = p; }
    if (act === "video-end-clear") M.video.end = "";
    if (act === "video-audio") { const p = await invoke("pick_path", { folder: false, filters: ["wav", "mp3", "flac", "m4a", "ogg"] }).catch(() => null); if (p) M.video.audio = p; }
    renderBackends();
  });

  const seedOf = (id) => { const v = $(id)?.value; return v === "" || v === undefined ? null : Number(v); };

  // 本机 sd.cpp 的额外参数（app.js 合并到 generate_media 请求里）
  MOD.mediaExtra = (kind) => kind === "image"
    ? { initImagePath: M.image.init || null, refImagePaths: M.image.refs, strength: M.image.init ? Number($("#mod-strength")?.value || 0.75) : null, seed: seedOf("#mod-image-seed") }
    : { initImagePath: M.video.init || null, endImagePath: M.video.end || null, videoFrames: Number($("#mod-video-frames")?.value || 33), seed: seedOf("#mod-video-seed") };

  // 外部后端：拦截生成按钮
  document.addEventListener("click", async (e) => {
    const btn = e.target.closest("#generate-image, #generate-video");
    if (!btn) return;
    const kind = btn.id === "generate-image" ? "image" : "video";
    const backend = $(`#mod-${kind}-backend`)?.value || "local";
    if (backend === "local") return;
    e.preventDefault(); e.stopImmediatePropagation();
    const prompt = $(kind === "image" ? "#image-prompt" : "#video-prompt").value.trim();
    if (!prompt) { toast("请先输入提示词", "error"); return; }
    const [w, h] = ($(kind === "image" ? "#image-size" : "#video-size")?.value || "512x512").split("x").map(Number);
    const status = $(`#${kind}-generation-status`);
    const result = $(`#${kind}-result-path`);
    const input = {
      prompt, negative: $(kind === "image" ? "#image-negative-prompt" : "#video-negative-prompt")?.value || "",
      width: w, height: h, steps: Number($(kind === "image" ? "#image-steps" : "#video-steps")?.value || 20),
      seed: seedOf(kind === "image" ? "#mod-image-seed" : "#mod-video-seed"),
      length: kind === "video" ? Number($("#mod-video-frames")?.value || 33) : null,
      images: kind === "image" ? [M.image.init, ...M.image.refs].filter(Boolean) : [M.video.init, M.video.end].filter(Boolean),
      audios: kind === "video" && M.video.audio ? [M.video.audio] : [],
    };
    btn.disabled = true; const old = btn.textContent; btn.textContent = "生成中…";
    const cancel = $(`#cancel-${kind}-generation`);
    if (cancel) { cancel.hidden = false; cancel.onclick = (ev) => { ev.stopImmediatePropagation(); invoke("comfy_cancel"); }; }
    status.textContent = backend === "webui" ? "正在请求 Stable Diffusion WebUI…" : "已提交到 ComfyUI…";
    try {
      const files = backend === "webui"
        ? await invoke("webui_generate", { input, strength: Number($("#mod-strength")?.value || 0.6) })
        : await invoke("comfy_generate", { workflowId: backend.slice(6), input });
      status.textContent = `完成，共 ${files.length} 个文件`;
      result.innerHTML = files.map((f) => `<span class="mod-no-i18n">${esc(f)}</span> <button class="text-button" type="button" data-open-file="${esc(f)}">打开</button>`).join("<br>");
      if (kind === "image") MOD.app?.loadGeneratedImages?.(files[0]);
      preview(files[0]);
      toast("生成完成");
    } catch (err) { status.textContent = `生成失败：${MOD.err(err)}`; toast("生成未完成", "error"); }
    finally { btn.disabled = false; btn.textContent = old; if (cancel) cancel.hidden = true; }
  }, true);

  async function preview(path) {
    if (!path || !/\.(mp4|webm|gif|webp|png|jpe?g)$/i.test(path)) return;
    try {
      const url = await invoke("read_media_data_url", { path });
      MOD.modal("生成结果", /\.(mp4|webm)$/i.test(path) ? `<video src="${url}" controls autoplay loop class="mod-preview-media"></video>` : `<img src="${url}" class="mod-preview-media" alt="">`, { wide: true });
    } catch { /* 大文件不预览 */ }
  }
  document.addEventListener("click", (e) => { const o = e.target.closest("[data-open-file]"); if (o) invoke("open_path", { path: o.dataset.openFile }).catch((err) => toast(MOD.err(err), "error")); });
  MOD.listen("comfy-progress", (e) => { const s = String(e.payload || ""); for (const k of ["image", "video"]) { const el = $(`#${k}-generation-status`); if (el && $(`#generate-${k}`)?.disabled) el.textContent = `ComfyUI：${s}`; } });

  MOD.mediaExt = { reload: loadComfy, state: M };
  window.addEventListener("hashchange", () => { if (["#image", "#video"].includes(location.hash)) loadComfy(); });
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", loadComfy); else loadComfy();
})();
