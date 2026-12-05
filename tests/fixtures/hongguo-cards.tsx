import {createRoot} from "react-dom/client";
import MediaCards from "../../src/plugins/MediaCards";

export function mount() {
  const element = document.createElement("section");
  element.id = "cover-test";
  element.style.cssText = "position:fixed;inset:0;z-index:9999;overflow:auto;background:white";
  document.body.append(element);
  const root = createRoot(element);
  return {
    show(urls: string[]) {
      root.render(<MediaCards pluginId="guo.hongguo" open={() => {}}
        items={urls.map((cover, index) => ({id: String(index), title: 'Cover ' + index, cover}))}/>);
    },
    close() { root.unmount(); element.remove(); },
  };
}
