// Real liquid-glass refraction (Snell's-law displacement map + specular rim) for a few hero
// surfaces: the composer and popovers. Everything else uses plain blur, which is far cheaper.
import { createLiquidGlass, type LiquidGlassOptions } from '@avenra/liquid-glass';
import type { Attachment } from 'svelte/attachments';

let enabled = true;

/** Turned off by the "Reduce effects" setting; existing glass keeps working until remounted. */
export function setLiquidEnabled(on: boolean) {
  enabled = on;
}

export function liquid(options: LiquidGlassOptions = {}): Attachment<HTMLElement> {
  return (el) => {
    if (!enabled) return;
    let handle: ReturnType<typeof createLiquidGlass> | null = null;
    // Wait a frame so the element has its final size and radius.
    const raf = requestAnimationFrame(() => {
      try {
        handle = createLiquidGlass(el, {
          bezelWidth: 18,
          glassThickness: 70,
          refractiveIndex: 1.5,
          blur: 0.6,
          saturation: 1.5,
          specularSlope: 0.6,
          ...options,
        });
        el.classList.add('liquid');
      } catch (err) {
        console.warn('liquid glass unavailable', err);
      }
    });
    return () => {
      cancelAnimationFrame(raf);
      handle?.destroy();
      el.classList.remove('liquid');
    };
  };
}
