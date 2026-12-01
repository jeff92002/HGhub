// Entirely synthetic accounts and challenges. No real service or credentials.
export const meta = {
  id: "fixture.forms", name: "虛構帳戶與表單", version: "1.0.0", protocol: 1,
  allowInsecureHttp: true, defaultHeaders: { "X-Fixture-Token": "local-fixture" },
};
export default function(hg) {
  const base = "__FIXTURE_BASE__";
  const user = () => ({ id: "synthetic-user", name: "虛構觀眾", avatar: base + "/cover.svg", stats: { 關注: 3 }, ignored: "drop" });
  return {
    media: {
      getDetail({ id }) { return { id, title: "虛構作品", playlists: [{ id: "main", episodes: [{ id: "one", index: 1 }] }] }; },
      resolvePlayback() { return { streams: [{ url: base + "/clip.mp4", format: "progressive" }] }; },
    },
    auth: {
      getMethods() { return { registerUrl: "https://accounts.example/register", ignored: "drop", methods: [
        { id: "password", label: "虛構帳戶登入", form: { title: "驗證虛構帳戶", fields: [
          { key: "account", type: "text", label: "帳戶", required: true },
          { key: "password", type: "password", label: "密碼", required: true },
          { key: "challenge", type: "hidden", value: "first" },
        ] } },
        { id: "direct", label: "直接登入虛構帳戶" },
      ] }; },
      async submit({ methodId, values }) {
        if (methodId === "direct") { await hg.storage.set("session", true); return { status: "ok", user: user() }; }
        if (values.account !== "viewer" || values.password !== "synthetic-password") throw new hg.PluginError("AUTH_INVALID", "虛構憑據不正確");
        if (!values.otp) return { status: "next", form: { title: "完成虛構驗證", submitLabel: "完成登入", fields: [
          { key: "challenge", type: "hidden", value: "second" },
          { key: "email", type: "email", label: "郵箱", required: true },
          { key: "number", type: "number", label: "驗證數字", required: true },
          { key: "region", type: "select", label: "區域", required: true, options: [{ value: "local", label: "本地" }] },
          { key: "otp", type: "otp", label: "短信碼", required: true },
          { key: "captcha", type: "captcha", label: "圖形驗證碼", required: true, image: base + "/cover.svg" },
        ] } };
        if (values.challenge !== "second" || values.otp !== "123456" || values.captcha !== "HGhub" || values.region !== "local" || values.number !== "12.5" || values.email !== "viewer@example.com") throw new hg.PluginError("AUTH_INVALID", "虛構驗證未通過");
        await hg.storage.set("session", true);
        return { status: "ok", user: user() };
      },
      async getProfile() { return await hg.storage.get("session") ? user() : null; },
      async logout() {
        try { if (await hg.storage.get("logout-failure")) throw new hg.PluginError("UPSTREAM_ERROR", "虛構退出接口暫不可用"); }
        finally { await hg.storage.delete("session"); }
      },
    },
    library: {
      async listMedia() {
        if (!await hg.storage.get("session")) throw new hg.PluginError("AUTH_REQUIRED", "請先登入虛構帳戶");
        return { items: [{ id: "cloud-one", title: "雲端虛構收藏", type: "short" }], next: null };
      },
    },
    updates: {
      check({items}) { return [...items.map(item => ({mediaId:item.mediaId,episodeCount:7,latestLabel:"更新至第七集"})),{mediaId:"not-requested",latestLabel:"忽略本條"}]; },
    },
    ui: {
      getActions() { return [
        { id: "alias", label: "設定虛構別名", description: "驗證多步操作與帳戶限制", form: { fields: [{ key: "alias", type: "text", label: "別名", required: true, value: "觀眾" }] } },
        { id: "expire", label: "模擬登入失效", form: { fields: [] } },
        { id: "logout-failure", label: "模擬退出接口失敗", form: { fields: [] } },
        { id: "cancel", label: "等待中的操作", form: { fields: [] } },
      ]; },
      async submit({ actionId, values }, ctx) {
        if (actionId === "cancel") { await new Promise(resolve => setTimeout(resolve, 5000)); await hg.storage.set("cancelled-operation", true); return { status: "ok", message: ctx.requestId }; }
        if (actionId === "expire") { await hg.storage.delete("session"); throw new hg.PluginError("AUTH_EXPIRED", "虛構登入已失效"); }
        if (!await hg.storage.get("session")) throw new hg.PluginError("AUTH_REQUIRED", "請先登入虛構帳戶");
        if (actionId === "logout-failure") { await hg.storage.set("logout-failure", true); return { status: "ok", message: "已啓用虛構退出失敗" }; }
        if (values.confirm !== "yes") return { status: "next", form: { title: "確認虛構別名", fields: [{ key: "confirm", type: "hidden", value: "yes" }] } };
        await hg.storage.set("alias", values.alias);
        return { status: "ok", message: "虛構別名已保存：" + values.alias };
      },
    },
  };
}
