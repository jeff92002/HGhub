import CoverImage from './CoverImage';
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type ButtonHTMLAttributes, type ReactNode } from "react";
import { useStore } from "../store";
import { ISearch, IPlayF, IChevR, IChevronDown, IClapper, ICheck, IList } from "../icons";
import { isMobile } from "../environment";
import { EmptySources, FilterControls, Notice, type OpenMedia } from "./BrowsePages";
import { useHost } from "./HostContext";
import { useAssetUrls } from "./MediaCards";
import { pluginError, type InstalledPlugin } from "./client";
import type { Category, Filter, FilterOption, MediaItem } from "./protocol";
import { usePagedPlugin, PageLoadMore } from "./usePagedPlugin";
import { usePluginRequests } from "./usePluginRequests";
import "./category.css";

const entries = [
  ["recommendations", "home.getSections", "推薦分區"], ["live", "live.resolve", "直播"],
  ["articles", "articles.list", "圖文"], ["feed", "feed.list", "資訊流"],
] as const;
type Kind = (typeof entries)[number][0];
type Branch = { plugin: InstalledPlugin; category: Category; key: string };
type Card = { item: MediaItem; cover?: string; posterKey?: string; plugin: InstalledPlugin };
type Lane = { cards: Card[]; busy: boolean; hasMore: boolean; more: () => void };
type Publish = (key: string, lane: Lane | null) => void;
const pluginKey = (p: InstalledPlugin) => JSON.stringify([p.meta.id, p.revision, p.endpoint?.url]);
const commonLabels: Record<string, string> = { "电影":"電影", "电视剧":"電視劇", "剧集":"劇集", "动漫":"動漫", "动画":"動畫", "综艺":"綜藝", "纪录片":"紀錄片", "短剧":"短劇" };
function displayLabel(label: string) {
  const name = label.normalize("NFKC").trim().replace(/\s+/g, " ");
  return Object.prototype.hasOwnProperty.call(commonLabels,name) ? commonLabels[name] : name;
}

function CategoryTree({ plugin, publish }: {
  plugin: InstalledPlugin; publish: (key: string, tree: Category[]) => void;
}) {
  const request = usePluginRequests(), key = pluginKey(plugin);
  const [attempt, retry] = useState(0), [error, setError] = useState("");
  useEffect(() => {
    let live = true;
    setError("");
    void request.read<Category[]>(plugin, "catalog.getCategories", {}).then(tree => {
      if (live) publish(key, tree);
    }).catch(e => { if (live) setError(pluginError(e)); });
    return () => { live = false; };
  }, [key, request, attempt, publish]);
  return error ? <div><Notice error={plugin.meta.name + " · " + error}/><button onClick={() => retry(n => n + 1)}>重試分類目錄</button></div> : null;
}

function ScrollableCategoryRow({ label, className, children }: {
  label: string; className: string; children: ReactNode;
}) {
  const drag = useRef<{ id: number; x: number; left: number } | null>(null);
  const dragged = useRef(false);
  return <nav aria-label={label} className={className} title="滾動滑鼠滾輪或左右拖動，瀏覽更多分類"
    onPointerDown={event => {
      dragged.current = false;
      const row = event.currentTarget;
      if (event.pointerType !== "mouse" || event.button !== 0 || row.scrollWidth <= row.clientWidth) return;
      if (event.clientY >= row.getBoundingClientRect().top + row.clientHeight) return;
      drag.current = { id: event.pointerId, x: event.clientX, left: row.scrollLeft };
      (event.target as Element).setPointerCapture(event.pointerId);
    }}
    onPointerMove={event => {
      const start = drag.current;
      if (!start || start.id !== event.pointerId) return;
      const distance = event.clientX - start.x;
      if (!dragged.current && Math.abs(distance) < 5) return;
      dragged.current = true;
      event.currentTarget.scrollLeft = start.left - distance;
    }}
    onLostPointerCapture={() => { drag.current = null; }}
    onClickCapture={event => {
      if (dragged.current && event.detail > 0) event.stopPropagation();
    }}
  >{children}</nav>;
}

function CategoryDirectory({ labels, selected, select }: {
  labels: Map<string, string>; selected: string; select: (name: string) => void;
}) {
  const active = useRef<HTMLButtonElement>(null);
  const bar = useRef<HTMLDivElement>(null);
  const [edges, setEdges] = useState({left:false, right:false});
  const contents = JSON.stringify([...labels]);
  useLayoutEffect(() => {
    const button = active.current, toolbar = bar.current;
    if (!button || !toolbar) return;
    const row = button.parentElement!;
    const measure = () => {
      // Measure against the full bar so the arrows never create their own overflow.
      const overflow = row.scrollWidth > toolbar.clientWidth + 1;
      const left = overflow && row.scrollLeft > 1;
      const right = overflow && row.scrollWidth - row.clientWidth - row.scrollLeft > 1;
      setEdges(old => old.left === left && old.right === right ? old : {left,right});
    };
    const reveal = () => {
      const item = button.getBoundingClientRect(), bounds = row.getBoundingClientRect();
      if (item.left < bounds.left) row.scrollLeft += item.left - bounds.left;
      else if (item.right > bounds.right) row.scrollLeft += Math.min(item.left - bounds.left, item.right - bounds.right);
      measure();
    };
    const wheel = (event: WheelEvent) => {
      if (event.ctrlKey || event.metaKey || event.shiftKey || Math.abs(event.deltaX) >= Math.abs(event.deltaY)) return;
      const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? parseFloat(getComputedStyle(button).lineHeight) :
        event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? row.clientWidth : 1;
      const before = row.scrollLeft;
      row.scrollLeft += event.deltaY * unit;
      if (row.scrollLeft !== before) event.preventDefault();
    };
    reveal();
    const observer = new ResizeObserver(reveal);
    observer.observe(row);
    for (const chip of row.children) observer.observe(chip);
    toolbar.addEventListener("wheel", wheel, {passive:false});
    row.addEventListener("scroll", measure, {passive:true});
    return () => {
      observer.disconnect();
      toolbar.removeEventListener("wheel", wheel);
      row.removeEventListener("scroll", measure);
    };
  }, [selected, contents]);
  const move = (direction: number) => {
    const row = active.current?.parentElement;
    if (row) row.scrollLeft += direction * Math.max(1, Math.round(row.clientWidth * 0.8));
  };
  const items = [["", labels.has("全部") ? "全部概覽" : "全部"], ...labels];
  const overflowing = edges.left || edges.right;
  return <div className="hg-directory-bar" ref={bar}>
    {overflowing && <button className="hg-directory-arrow hg-directory-left" aria-label="向左捲動分類" disabled={!edges.left} onClick={() => move(-1)}><IChevR size={18}/></button>}
    <ScrollableCategoryRow className="hg-directory" label="分類目錄">
      {items.map(([key,label]) => <button key={key} ref={selected === key ? active : undefined}
        aria-pressed={selected === key} onClick={() => select(key)}>{label}</button>)}
    </ScrollableCategoryRow>
    {overflowing && <button className="hg-directory-arrow hg-directory-right" aria-label="向右捲動分類" disabled={!edges.right} onClick={() => move(1)}><IChevR size={18}/></button>}
  </div>;
}

function ContentNavigation({sources, hasFilms, open}: {
  sources: InstalledPlugin[]; hasFilms: boolean; open: (kind: Kind, id: string) => void;
}) {
  const [picker, setPicker] = useState<Kind | null>(null);
  const routes = entries.map(([kind, method, label]) => ({
    kind, label, providers: sources.filter(source => source.methods.includes(method)),
  })).filter(route => route.providers.length);
  const expanded = routes.find(route => route.kind === picker && route.providers.length > 1);
  if (!routes.length) return null;
  return <nav className="hg-content-nav" aria-label="內容類型">
    <div className="hg-content-links">
      {hasFilms && <span className="hg-current-content" aria-current="page"><IClapper size={18}/>影片</span>}
      {routes.map(({kind, label, providers}) => {
        const multiple = providers.length > 1;
        return <button key={kind} aria-expanded={multiple ? expanded?.kind === kind : undefined}
          aria-label={multiple ? label+" · 選擇片源" : label+" · "+providers[0].meta.name}
          onClick={() => multiple ? setPicker(expanded?.kind === kind ? null : kind) : open(kind, providers[0].meta.id)}>
          {label}{multiple ? <IChevronDown size={14}/> : <IChevR size={14}/>}
        </button>;
      })}
    </div>
    {expanded && <div className="hg-content-providers" role="group" aria-label={expanded.label+"片源"}>
      <span>選擇片源</span>{expanded.providers.map(source =>
        <button key={source.meta.id} aria-label={expanded.label+" · "+source.meta.name}
          onClick={() => open(expanded.kind, source.meta.id)}>{source.meta.name}<IChevR size={14}/></button>)}
    </div>}
  </nav>;
}

function CategoryListing({ branch, preview, publish }: { branch: Branch; preview: boolean; publish: Publish }) {
  const { plugin, category } = branch, nodes = [category, ...(category.children || [])];
  const [id, setId] = useState(nodes[1]?.id || category.id);
  const node = nodes.find(c => c.id === id)!;
  return <div className="hg-list-controls">
    {nodes.length > 1 && <fieldset className="hg-choice-row"><legend>{plugin.meta.name} · 子分類</legend>
      {nodes.map(c => <button key={c.id} aria-pressed={id === c.id} onClick={() => setId(c.id)}>{c.label}</button>)}
    </fieldset>}
    <CategoryQuery key={id} branch={branch} node={node} preview={preview} publish={publish}/>
  </div>;
}

function CategoryQuery({ branch, node, preview, publish }: { branch: Branch; node: Category; preview: boolean; publish: Publish }) {
  const { plugin, key } = branch, request = usePluginRequests();
  const [options, setOptions] = useState<{filters?: Filter[]; sorts?: FilterOption[]}>(node);
  const [values, setValues] = useState<Record<string,string[]>>({}), [sort, setSort] = useState("");
  const [error, setError] = useState(""), [attempt, retry] = useState(0);
  useEffect(() => {
    if (!plugin.methods.includes("catalog.getFilters")) return;
    let live = true; setError("");
    void request.read<typeof options>(plugin, "catalog.getFilters", {categoryId: node.id}).then(result => {
      if (live) setOptions(result);
    }).catch(e => { if (live) setError(pluginError(e)); });
    return () => { live = false; };
  }, [key, node.id, request, attempt]);
  const list = usePagedPlugin<MediaItem>({plugin, method:"catalog.list", args:{categoryId:node.id, filters:values, sort:sort || undefined}, limit:preview ? 8 : 40});
  const items = list.page?.items;
  const urls = useAssetUrls(plugin.meta.id, (items || []).flatMap(i => i.cover ? [i.cover] : []));
  const more = useRef(list.more); more.current = list.more;
  useLayoutEffect(() => {
    let image = 0;
    const scope = pluginKey(plugin);
    const cards = (items || []).map(item => {
      const cover = item.cover ? urls[image++] : undefined;
      const posterKey = cover && plugin.meta.id === "guo.hongguo" ? JSON.stringify([scope, item.cover]) : undefined;
      return {item, plugin, cover, posterKey};
    });
    publish(key, { cards, busy:list.busy || (!list.page && !list.error), hasMore:!!list.page?.next && !list.error, more:() => more.current() });
    return () => publish(key, null);
  }, [items, urls, list.page, list.busy, list.error, key, publish, plugin]);
  return <>
    {(!!options.filters?.length || !!options.sorts?.length) && <section className="hg-options" aria-label={plugin.meta.name+"篩選與排序"}>
      <div className="hg-options-head">
        <h3>{plugin.meta.name}</h3>
        {(sort || Object.values(values).some(ids => ids.length)) && <button onClick={() => { setValues({}); setSort(""); }}>重設篩選與排序</button>}
      </div>
      {!!options.filters?.length && <FilterControls filters={options.filters} values={values} change={setValues}/>}
      {!!options.sorts?.length && <fieldset className="hg-choice-row"><legend>排序</legend>
        <button aria-pressed={!sort} onClick={() => setSort("")}>預設</button>
        {options.sorts.map(s => <button key={s.id} aria-pressed={sort === s.id} onClick={() => setSort(s.id)}>{s.label}</button>)}
      </fieldset>}
    </section>}
    {error && <><Notice error={plugin.meta.name + " · " + error}/><button onClick={() => retry(n => n + 1)}>重試篩選</button></>}
    {(list.error || list.warning) && <Notice error={plugin.meta.name + " · " + (list.error || list.warning)}/>}
    {list.error && <button onClick={list.retry}>重試分類</button>}
  </>;
}

const cardKey = ({plugin, item}: Card) => JSON.stringify([plugin.meta.id, item.id]);

// Categories own separate broker sessions. Choose a URL from the currently mounted
// owners and keep that choice as later sections publish the same protected image.
function useCategoryPosters(lanes: Map<string, Lane>) {
  const previous = useRef(new Map<string, string>());
  const posters = useMemo(() => {
    const live = new Map<string, string>();
    for (const lane of lanes.values()) for (const card of lane.cards) {
      const key = card.posterKey;
      if (!key || !card.cover) continue;
      if (!live.has(key) || previous.current.get(key) === card.cover) live.set(key, card.cover);
    }
    return live;
  }, [lanes]);
  useLayoutEffect(() => { previous.current = posters; }, [posters]);
  return posters;
}

function interleave(active: (Lane | undefined)[], preview: boolean, posters: Map<string, string>) {
  const cards: Card[] = [], seen = new Set<string>();
  const max = Math.max(0,...active.map(l => l?.cards.length || 0));
  for (let index = 0; index < max && (!preview || cards.length < 8); index++) {
    for (const lane of active) {
      const card = lane?.cards[index]; if (!card) continue;
      const id = cardKey(card);
      if (!seen.has(id)) {
        seen.add(id);
        const cover = card.posterKey && posters.get(card.posterKey);
        cards.push(cover && cover !== card.cover ? {...card, cover} : card);
      }
      if (preview && cards.length === 8) break;
    }
  }
  return cards;
}

function CatalogDetails({card, label, open}: {card: Card; label: string; open: OpenMedia}) {
  const {plugin, item, cover} = card;
  const request = usePluginRequests();
  const [extra, setExtra] = useState<MediaItem>();
  useEffect(() => {
    if (item.description || !plugin.methods.includes("media.getDetail")) return;
    let live = true;
    void request.read<MediaItem>(plugin, "media.getDetail", {id:item.id})
      .then(detail => { if (live) setExtra(detail); })
      .catch(() => { /* The full details page offers retry; the listing still works. */ });
    return () => { live = false; };
  }, [request, plugin, item.id, item.description]);
  const media = {...item, ...extra};
  const image = media.backdrop || (!cover && !item.cover ? media.cover : undefined);
  const [backdrop] = useAssetUrls(plugin.meta.id, image ? [image] : []);
  const picture = backdrop || cover;
  const duration = media.durationSec ? Math.ceil(media.durationSec / 60) + " 分鐘" : undefined;
  return <aside className="hg-film-detail" aria-label="所選影片詳情">
    <div className="hg-catalog-cover">{picture ? <CoverImage key={picture} src={picture} alt=""/> : <span>{media.title.slice(0,2)}</span>}</div>
    <div className="hg-catalog-body"><h2>{media.title}</h2><p className="hg-meta">{[media.tags?.[0] || label, media.year, duration].filter(Boolean).join(" · ")}</p>
      <button className="hg-open-film" aria-haspopup="dialog" onClick={() => open(plugin.meta.id,item.id)}><IPlayF size={19}/>查看分集與播放</button>
      {media.description && <p className="hg-synopsis">{media.description}</p>}
      <dl><dt>片源</dt><dd>{plugin.meta.name}</dd>{!!media.episodeCount && <><dt>集數</dt><dd>{media.episodeCount} 集</dd></>}</dl>
    </div>
  </aside>;
}

function CategoryGroup({ label, branches, preview, select, open, lanes, publish, cards, grid, focused, pick }: {
  label: string; branches: Branch[]; preview: boolean; select: () => void; open: OpenMedia;
  lanes: Map<string,Lane>; publish: Publish; cards: Card[]; grid: boolean; focused?: Card; pick: (card: Card) => void;
}) {
  const filmId = useId();
  const section = useRef<HTMLElement>(null), [visible, setVisible] = useState(!preview);
  useEffect(() => {
    if (visible || !section.current) return;
    const observer = new IntersectionObserver(entries => {
      if (entries.some(e => e.isIntersecting)) { setVisible(true); observer.disconnect(); }
    }, {root:section.current.closest(".hpp-scroll"),rootMargin:"240px"});
    observer.observe(section.current);
    return () => observer.disconnect();
  }, [visible]);
  const active = branches.map(b => lanes.get(b.key));
  const busy = active.some(l => !l || l.busy);
  function filmButton(card: Card): ButtonHTMLAttributes<HTMLButtonElement> {
    const showEpisodes = () => open(card.plugin.meta.id, card.item.id);
    return {
      "aria-haspopup": "dialog", "aria-pressed": card === focused,
      title: "按一下選取，按兩下選集與播放",
      onClick: event => {
        pick(card);
        if (event.detail === 0) showEpisodes(); // Native keyboard or assistive activation.
      },
      onDoubleClick: showEpisodes,
    };
  }
  return <section className="hg-group" ref={section} aria-label={label}>
    <header><div className="hg-result-heading"><h2>{label}</h2>{cards.length > 0 && <span>顯示 {cards.length} 部</span>}</div>{preview && <button onClick={select} aria-label={"查看全部 · "+label}>查看全部<IChevR size={15}/></button>}</header>
    {visible && branches.map(branch => <CategoryListing key={branch.key} branch={branch} preview={preview} publish={publish}/>)}
    {grid ? <div className="hpp-cards hg-grid">{cards.map(card =>
      <div className="hg-grid-item" key={cardKey(card)}><button className="hpp-media-card" {...filmButton(card)}>
        <div className="hpp-poster">{card.cover ? <CoverImage src={card.cover} alt="" loading="lazy"/> : <span>{card.item.title.slice(0,2)}</span>}{card.item.badge && <small>{card.item.badge}</small>}</div>
        <strong>{card.item.title}</strong><p>{card.plugin.meta.name}</p>
      </button>{card === focused && <button className="hg-grid-play" aria-label={"選集播放 · "+card.item.title} onClick={() => open(card.plugin.meta.id, card.item.id)}><IPlayF size={14}/>選集</button>}</div>)}</div> : cards.length > 0 && <div className="hg-film-list">
      <div className="hg-film-columns" aria-hidden="true"><span>片名</span><span>片源</span><span>年份</span></div>
      {cards.map((card,index) => <div key={cardKey(card)} className="hg-film-entry">
        <button id={filmId+index} className="hg-film-row" {...filmButton(card)}>
          <span className="hg-film-name"><span className="hg-thumb">{card.cover ? <CoverImage src={card.cover} alt="" loading="lazy"/> : card.item.title.slice(0,2)}</span>
            <span><strong>{card.item.title}</strong><small>{[card.item.badge || card.item.tags?.[0] || label, card.item.durationSec ? Math.ceil(card.item.durationSec/60) + " 分鐘" : undefined].filter(Boolean).join(" · ")}</small></span>
          </span><span className="hg-film-source">{card.plugin.meta.name}</span><span className="hg-film-year">{card.item.year || "—"}</span>
        </button>
        <button className="hg-row-episodes" aria-label="選集與播放" aria-describedby={filmId+index} aria-haspopup="dialog"
          onClick={() => { pick(card); open(card.plugin.meta.id, card.item.id); }}><IList size={16}/>選集</button>
      </div>)}
    </div>}
    {!visible && <div className="hg-placeholder" aria-hidden="true"/>}
    {busy && visible && <p role="status">正在載入…</p>}
    {!busy && !cards.length && <p>暫無作品</p>}
    {!preview && active.some(l => l?.hasMore) && <PageLoadMore next="more" busy={busy} error="" more={() => active.forEach(l => { if (l?.hasMore && !l.busy) l.more(); })}/>}
  </section>;
}

export default function PluginCategory({open,manage,openContent}: {open:OpenMedia;manage:()=>void;openContent:(kind:Kind,id:string)=>void}) {
  const {sources,prefs,setPrefs} = useHost();
  const available = sources.filter(p => p.methods.includes("catalog.getCategories") || entries.some(([,method]) => p.methods.includes(method)));
  const chosen = available.filter(p => !prefs.excludedCategoryIds.includes(p.meta.id));
  const catalogs = chosen.filter(p => p.methods.includes("catalog.getCategories"));
  const [trees,setTrees] = useState<Map<string,Category[]>>(() => new Map());
  const publishTree = useCallback((key:string,tree:Category[]) => setTrees(old => old.get(key) === tree ? old : new Map(old).set(key,tree)),[]);
  const [selection,select] = useState("");
  const labels = new Map<string,string>(), groups = new Map<string,Branch[]>();
  for (const plugin of catalogs) for (const category of trees.get(pluginKey(plugin)) || []) {
    const label = displayLabel(category.label), name = label.toLowerCase();
    if (!groups.has(name)) { groups.set(name,[]); labels.set(name,label); }
    groups.get(name)!.push({plugin,category,key:JSON.stringify([pluginKey(plugin),category.id])});
  }
  const selected = labels.size === 1 ? labels.keys().next().value! : labels.has(selection) ? selection : "";
  const allSources = available.length === chosen.length;
  const toggle = (id: string) => {
    const excluded = prefs.excludedCategoryIds;
    if (allSources && available.length > 1) {
      setPrefs({excludedCategoryIds:[...excluded,...available.filter(p => p.meta.id !== id).map(p => p.meta.id)]});
    } else {
      setPrefs({excludedCategoryIds:excluded.includes(id) ? excluded.filter(x => x !== id) : [...excluded,id]});
    }
  };
  const [lanes, setLanes] = useState<Map<string,Lane>>(() => new Map());
  const publish = useCallback<Publish>((key, lane) => setLanes(old => {
    const next = new Map(old); if (lane) next.set(key,lane); else next.delete(key); return next;
  }), []);
  const app = useStore();
  const grid = app.cardColumns > 0;
  const [picked, setPicked] = useState<{group:string; id:string}>();
  const posters = useCategoryPosters(lanes);
  const sections = [...groups].filter(([name]) => !selected || name === selected).map(([name, branches]) => ({
    name, branches, cards: interleave(branches.map(b => lanes.get(b.key)), !selected, posters),
  }));
  const pickedGroup = sections.find(group => group.name === picked?.group);
  const chosenCard = pickedGroup?.cards.find(card => cardKey(card) === picked?.id);
  const currentGroup = chosenCard ? pickedGroup : sections.find(group => group.cards.length);
  const focused = chosenCard || currentGroup?.cards[0];
  return <div className={"hpp-page hpp-category-page refined-page hg-catalog"+(isMobile?" refined-mobile":"")}>
    <div className="hpp-scroll"><div className="hpp-content">
      <header className="hg-catalog-head">
        <h1>分類</h1>
        <ContentNavigation sources={chosen} hasFilms={!!catalogs.length} open={openContent}/>
        <button onClick={() => app.setTab("search")}><ISearch size={17}/>搜尋</button>
      </header>
      {!available.length ? <EmptySources manage={manage}/> : !chosen.length && <p>請選擇要顯示的片源。</p>}
      {catalogs.map(p => <CategoryTree key={pluginKey(p)} plugin={p} publish={publishTree}/>)}
      {catalogs.length > 0 && !labels.size && catalogs.every(p => trees.has(pluginKey(p))) && <p>片源暫未提供分類。</p>}
      {catalogs.some(p => !trees.has(pluginKey(p))) && !labels.size && <span className="sr-only">正在讀取分類目錄</span>}
      {!!available.length && <nav className="hg-sources" aria-label="分類片源"><h2>片源</h2><div className="hg-source-buttons">
        <button aria-pressed={allSources} onClick={() => setPrefs({excludedCategoryIds:prefs.excludedCategoryIds.filter(id => !available.some(p => p.meta.id === id))})}>全部片源</button>
        {available.map(p => <button key={p.meta.id} aria-pressed={!prefs.excludedCategoryIds.includes(p.meta.id)} onClick={() => toggle(p.meta.id)}>
          <span className="hg-source-check" aria-hidden="true">{!prefs.excludedCategoryIds.includes(p.meta.id) && <ICheck size={12}/>}</span>{p.meta.name}</button>)}
      </div></nav>}
      {labels.size > 1 && <CategoryDirectory labels={labels} selected={selected} select={select}/>}
      <div className={"hg-category-layout" + (!grid && focused ? " hg-workbench" : "")}>
        <div className="hg-results">{sections.map(({name,branches,cards}) =>
          <CategoryGroup key={JSON.stringify([name,!!selected])} label={labels.get(name)!} branches={branches}
            preview={!selected} select={() => select(name)} open={open} lanes={lanes} publish={publish} grid={grid}
            cards={cards} focused={currentGroup?.name === name ? focused : undefined} pick={card => setPicked({group:name, id:cardKey(card)})}/>)}</div>
        {!grid && focused && currentGroup && <CatalogDetails key={JSON.stringify([pluginKey(focused.plugin),focused.item.id])}
          card={focused} label={labels.get(currentGroup.name)!} open={open}/>}
      </div>

    </div></div>
  </div>;
}
