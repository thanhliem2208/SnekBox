(() => {
  const preference = window.matchMedia('(prefers-reduced-motion: reduce)');
  const stiffness = 400;
  const damping = 30;
  const duration = 550;
  const decay = damping / 2;
  const damped = Math.sqrt(stiffness - decay ** 2);
  const response = time => 1 - Math.exp(-decay * time) * (Math.cos(damped * time) + decay / damped * Math.sin(damped * time));
  const samples = Array.from({ length: 61 }, (_, index) => index === 60 ? 1 : response(index / 60 * duration / 1000));
  const easing = `linear(${samples.map(value => value.toFixed(5)).join(',')})`;
  const supportsSpring = CSS.supports('transition-timing-function', easing);
  document.documentElement.style.setProperty('--motion-spring', supportsSpring ? easing : 'cubic-bezier(0.22, 1, 0.36, 1)');
  const cards = '.panel, .metric-card, .service-card, .tool-card, .dt-card';
  const entered = new WeakSet();
  const active = new Map();

  document.addEventListener('pointermove', event => {
    if (preference.matches || event.pointerType === 'touch') return;
    const card = event.target.closest?.('.tab-view .panel, .tab-view .service-card, .tab-view .tool-card');
    if (!card) return;
    const bounds = card.getBoundingClientRect();
    card.style.setProperty('--card-pointer', (event.clientX - bounds.left) + 'px ' + (event.clientY - bounds.top) + 'px');
  }, { passive: true });

  function animate(element, type, delay = 0) {
    if (preference.matches || !element.getClientRects().length) return;
    active.get(element)?.cancel();
    const floating = type === 'floating';
    const animation = element.animate([
      { opacity: 0, filter: "blur(4px)", transform: floating ? 'translateY(10px) scale(0.985)' : 'translateY(8px)' },
      { opacity: 1, filter: 'blur(0px)', transform: 'translateY(0) scale(1)' }
    ], {
      duration: floating ? duration : 360,
      easing: floating && supportsSpring ? easing : 'cubic-bezier(0.22, 1, 0.36, 1)',
      delay,
      fill: 'backwards'
    });
    active.set(element, animation);
    animation.finished.catch(() => {}).finally(() => {
      if (active.get(element) === animation) active.delete(element);
    });
  }

  function enter(root, replay = false, offset = 0) {
    const candidates = [...(root.matches(cards) ? [root] : []), ...root.querySelectorAll(cards)];
    let index = offset;
    for (const element of candidates) {
      if ((!replay && entered.has(element)) || element.parentElement.closest(cards) || !element.getClientRects().length) continue;
      entered.add(element);
      animate(element, 'card', Math.min(index++ * 45, 180));
    }
    return index;
  }

  const observer = new MutationObserver(records => {
    const additions = new Set();
    const entrances = new Set();
    for (const record of records) {
      const element = record.target;
      if (record.type === 'childList') {
        for (const node of record.addedNodes) if (node instanceof HTMLElement) additions.add(node);
      } else if (record.attributeName === 'open' && element.matches('.modal[open]')) {
        animate(element, 'floating');
      } else if (record.attributeName === 'hidden' && !element.hidden && element.matches('.ai-window, .ctx-menu')) {
        animate(element, 'floating');
      } else if (record.attributeName === 'data-mobile-nav' && element.dataset.mobileNav === 'open') {
        animate(document.querySelector('.navigation'), 'floating');
      } else if (record.attributeName === 'class' && element.matches('.tab-view--active') && !record.oldValue?.split(' ').includes('tab-view--active')) {
        entrances.add(element);
      }
    }
    let offset = 0;
    for (const root of entrances) offset = enter(root, true, offset);
    for (const root of additions) {
      if (root.matches('.dt-menu')) animate(root, 'floating');
      offset = enter(root, false, offset);
    }
  });
  observer.observe(document.body, {
    subtree: true,
    childList: true,
    attributes: true,
    attributeOldValue: true,
    attributeFilter: ['open', 'hidden', 'data-mobile-nav', 'class']
  });
  preference.addEventListener('change', () => {
    if (preference.matches) for (const animation of active.values()) animation.cancel();
  });
  enter(document.body);
})();
