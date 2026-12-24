// 设置页布局：左侧分类导航 + 右侧“名称 / 说明 | 控件”的行式设置（MOD 自己的实现）。
// 只调整 DOM 结构，不改动任何控件的 id 或事件，原有逻辑照常工作。
(function () {
  "use strict";
  const ICONS = {
    "#settings": '<circle cx="12" cy="12" r="3"/><path d="M12 2.5v3M12 18.5v3M4.2 4.2l2.1 2.1M17.7 17.7l2.1 2.1M2.5 12h3M18.5 12h3M4.2 19.8l2.1-2.1M17.7 6.3l2.1-2.1"/>',
    "#kb": '<path d="M5 4.5h10.5A3.5 3.5 0 0 1 19 8v11.5H8.5A3.5 3.5 0 0 1 5 16z"/><path d="M5 16a3.5 3.5 0 0 1 3.5-3.5H19"/>',
    "#extensions": '<path d="M9 3.5h6v4h4v6h-4v4H9v-4H5v-6h4z"/>',
    "#tools": '<path d="M4 7h11M15 4l3 3-3 3M20 17H9M9 14l-3 3 3 3"/>',
    "#remote": '<path d="M2.5 9a14 14 0 0 1 19 0M6 12.5a9 9 0 0 1 12 0M9.5 16a4 4 0 0 1 5 0"/><circle cx="12" cy="19.5" r="1"/>',
  };
  const svg = (d) => `<svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
  const isControl = (el) => el && (el.matches("input:not([type=checkbox]):not([type=radio]),select,textarea,.input-with-button") || (el.matches("div") && !!el.querySelector(":scope > input, :scope > select") && !el.matches(".settings-actions")));
  const isHelp = (el) => el && el.matches("p.tiny, p.muted");

  function splitPages() {
    document.querySelectorAll(".page").forEach((page) => {
      const nav = page.querySelector(":scope > .settings-subnav");
      if (!nav || page.classList.contains("settings-split")) return;
      page.classList.add("settings-split");
      nav.querySelectorAll("a").forEach((a) => {
        const d = ICONS[a.getAttribute("href")];
        if (d && !a.querySelector("svg")) a.insertAdjacentHTML("afterbegin", svg(d));
      });
    });
  }

  function rowify(card) {
    if (card.dataset.rows) return;
    card.dataset.rows = "1";
    const kids = [...card.children];
    for (let i = 0; i < kids.length; i++) {
      const label = kids[i];
      if (!label.matches("label") || label.querySelector("input,select,textarea")) continue;
      const control = kids[i + 1];
      if (!isControl(control)) continue;
      const row = document.createElement("div"); row.className = "set-row";
      const left = document.createElement("div"); left.className = "set-row-text";
      const right = document.createElement("div"); right.className = "set-row-control";
      label.before(row); row.append(left, right); left.append(label); right.append(control);
      let j = i + 2;
      // 紧跟的隐藏输入框（例如自定义镜像地址）属于同一个控件
      while (kids[j] && kids[j].matches("input[hidden], input#settings-hf-endpoint-custom")) { right.append(kids[j]); j++; }
      while (isHelp(kids[j])) { left.append(kids[j]); j++; }
      i = j - 1;
    }
  }

  function apply() {
    splitPages();
    document.querySelectorAll("#settings-form > article.card").forEach(rowify);
  }
  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", apply); else apply();
  window.addEventListener("hashchange", () => { if (location.hash === "#settings") apply(); });
})();
