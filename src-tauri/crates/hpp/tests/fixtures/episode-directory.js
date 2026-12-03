export const meta = {id: "fixture.episodes", name: "Episode directory", version: "1.0.0", protocol: 1};

export default function(hg) {
  return {
    media: {
      getDetail({id}) {
        const html = ["<html><body><h1>Series</h1><button>Episodes</button>"];
        for (let line = 1; line <= 6; line++) {
          html.push(`<section><h2>Line ${line}</h2><ul>`);
          for (let ep = 1; ep <= 240; ep++) {
            html.push(`<li class="episode" data-index="${ep}"><a class="play" href="/watch/${line}/${ep}"><span class="number">Episode ${ep}</span></a></li>`);
          }
          html.push("</ul></section>");
        }
        html.push("</body></html>");
        const sections = hg.html.parse(html.join("")).select("section");
        const playlists = sections.map((section, i) => ({
          id: String(i + 1),
          episodes: section.select("li.episode a").map((link, j) => ({
            id: link.attr("href"), index: j + 1
          }))
        }));
        return {id, title: "Series", playlists};
      },
      resolvePlayback() { return {streams: []}; }
    }
  };
}
