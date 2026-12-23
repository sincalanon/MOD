(function (root, factory) {
  const api = factory();
  if (typeof module === "object" && module.exports) module.exports = api;
  else root.ModAppVersion = api;
})(globalThis, function () {
  async function updateFooterVersion(element, getVersion) {
    if (!element || typeof getVersion !== "function") return false;
    try {
      const version = String(await getVersion() ?? "").trim().replace(/^v/i, "");
      if (!version) return false;
      element.textContent = `MOD · v${version}`;
      return true;
    } catch {
      return false;
    }
  }

  return { updateFooterVersion };
});
