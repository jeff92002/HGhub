import {useEffect, useRef, useState, type RefObject, type ImgHTMLAttributes} from 'react';
import {acquireCover} from './hongguoCover';

type Props = ImgHTMLAttributes<HTMLImageElement>;

export default function CoverImage(props: Props) {
  if (!props.src?.endsWith('#hongguo-cover')) return <img {...props}/>;
  return <HongguoImage key={props.src} {...props} src={props.src}/>;
}

function HongguoImage({src, ...props}: Props & {src: string}) {
  const element = useRef<HTMLImageElement>(null);
  const picture = usePosterUrl(src, element, props.loading === 'lazy');
  return <img {...props} ref={element} src={picture}/>;
}

export function usePosterUrl(src?: string, element?: RefObject<HTMLImageElement | null>, lazy = false) {
  const [picture, setPicture] = useState<{source: string; url: string}>();
  useEffect(() => {
    if (!src?.endsWith('#hongguo-cover')) return;
    const img = element?.current;
    let live = true;
    let release: (() => void) | undefined;
    const load = () => {
      void acquireCover(src).then(cover => {
        if (!live) { cover.release(); return; }
        release = cover.release;
        setPicture({source: src, url: cover.address});
      }).catch(() => {
        if (live) img?.dispatchEvent(new Event('error'));
      });
    };
    let observer: IntersectionObserver | undefined;
    if (lazy && img && typeof IntersectionObserver !== 'undefined') {
      observer = new IntersectionObserver(entries => {
        if (entries.some(entry => entry.isIntersecting)) { observer?.disconnect(); load(); }
      }, {rootMargin: '160px'});
      observer.observe(img);
    } else load();
    return () => { live = false; observer?.disconnect(); release?.(); };
  }, [src, element, lazy]);
  if (!src?.endsWith('#hongguo-cover')) return src;
  return picture?.source === src ? picture.url : undefined;
}
