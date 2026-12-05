// An original API v1 CommonJS module. The fixture server provides the catalogue and local video.
const base = "__FIXTURE_BASE__";
function read(path) {
  return JSON.parse(host.fetchText({url: base + path}).body);
}
function drama() {
  return {id: host.dramaId("garden"), source: host.source, sourceId: "garden", title: "小果合成影片"};
}
module.exports = {
  categories() { return [{id: "films", name: "測試影片"}]; },
  catalogPage(page, category) { return {items: page === 1 && category === "films" ? [drama()] : [], hasMore: false}; },
  search(page, query) {
    const found = read("/guo/search?query=" + encodeURIComponent(query));
    return {items: page === 1 && found.available ? [drama()] : [], hasMore: false};
  },
  detail(sourceId) {
    if (sourceId !== "garden") throw Error("Unknown film");
    return {
      drama: drama(),
      chapters: read("/guo/detail").chapters.map((label, i) => ({
        id: host.chapterId(sourceId, String(i + 1)), source: host.source, title: label, currentEpisode: i + 1,
      })),
    };
  },
  resolveMedia(task) {
    if (task.dramaId !== host.dramaId("garden")) throw Error("Wrong film");
    if (task.chapter.id === host.chapterId("garden", "2")) return {url: base + "/guo/second.mp4"};
    if (task.chapter.id === host.chapterId("garden", "3")) return host.prepareWebMedia({url: base + "/guo/hls/list.m3u8"}, "測試片源");
    throw Error("The selected fixture episode is unavailable");
  },
};
