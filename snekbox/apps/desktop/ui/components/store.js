const snekbox = window.SnekBox || (window.SnekBox = {});

snekbox.createPoller = (run, delay) => {
  let enabled = false;
  let running = false;
  let pending = false;
  let oneShot = false;
  let timer = null;

  function cancelTimer() {
    clearTimeout(timer);
    timer = null;
  }

  async function tick() {
    if (!enabled && !oneShot) return;
    cancelTimer();
    if (running) {
      pending = true;
      return;
    }
    running = true;
    oneShot = false;
    try {
      await run();
    } finally {
      running = false;
      const wait = pending ? 0 : delay;
      pending = false;
      if (enabled || oneShot) timer = setTimeout(tick, wait);
    }
  }

  return {
    wake: tick,
    wakeOnce() {
      oneShot = true;
      return tick();
    },
    setEnabled(value) {
      if (enabled === value) return;
      enabled = value;
      if (enabled) return tick();
      else {
        pending = false;
        oneShot = false;
        cancelTimer();
      }
    }
  };
};

snekbox.windowVisible = !window.__TAURI__;
snekbox.isWindowVisible = () => snekbox.windowVisible && !document.hidden;

for (const suffix of ['pinned-sites', 'ai-history']) {
  try {
    const current = `snekbox:${suffix}`;
    const legacy = localStorage.getItem(`mystack:${suffix}`);
    if (localStorage.getItem(current) === null && legacy !== null && Array.isArray(JSON.parse(legacy))) {
      localStorage.setItem(current, legacy);
    }
  } catch {}
}

snekbox.state = {
  current: null,
  activeView: 'dashboard',
  selectedSiteDetail: '',
  pending: false,
  databases: [],
  databasesDetailed: [],
  pinnedSites: new Set(),
  selectedProjectNames: new Set(),
  labels: {
    running: 'Đang chạy',
    stopped: 'Đã dừng',
    starting: 'Đang khởi động',
    stopping: 'Đang dừng',
    error: 'Lỗi',
    missing: 'Chưa có'
  }
};

try {
  const savedPins = JSON.parse(localStorage.getItem('snekbox:pinned-sites') || '[]');
  if (Array.isArray(savedPins)) snekbox.state.pinnedSites = new Set(savedPins);
} catch {}

snekbox.savePinnedSites = () => {
  try {
    localStorage.setItem('snekbox:pinned-sites', JSON.stringify([...snekbox.state.pinnedSites]));
  } catch {}
};

snekbox.showNotice = (message, error = false) => {
  const el = document.querySelector('#notice');
  if (!el) return;
  el.textContent = message || '';
  el.hidden = !message;
  el.classList.toggle('notice--error', Boolean(error));
};

snekbox.formatBytes = bytes => {
  const num = Number(bytes || 0);
  if (num <= 0) return '0 B';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  const idx = Math.min(units.length - 1, Math.floor(Math.log(num) / Math.log(1024)));
  const val = num / Math.pow(1024, idx);
  return `${val >= 100 || idx === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[idx]}`;
};

snekbox.formatUptime = seconds => {
  const sec = Math.max(0, Math.floor(Number(seconds || 0)));
  if (sec < 60) return `${sec}s`;
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min}m ${sec % 60}s`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return `${hr}h ${min % 60}m`;
  const days = Math.floor(hr / 24);
  return `${days}d ${hr % 24}h`;
};

snekbox.timeAgo = iso => {
  if (!iso) return '—';
  const ts = Date.parse(iso);
  if (Number.isNaN(ts)) return iso;
  const diff = Math.max(0, Math.floor((Date.now() - ts) / 1000));
  if (diff < 60) return 'Vừa xong';
  if (diff < 3600) return `${Math.floor(diff / 60)} phút trước`;
  if (diff < 86400) return `${Math.floor(diff / 3600)} giờ trước`;
  return new Date(ts).toLocaleDateString('vi-VN');
};

snekbox.searchText = value => String(value || '')
  .normalize('NFD')
  .replace(/[\u0300-\u036f]/g, '')
  .replace(/[đĐ]/g, 'd')
  .toLowerCase();

snekbox.phpRuntimeLabel = (name = 'PHP') => {
  const version = name.match(/^php[\s_-]*(\d+[._]\d+(?:[._]\d+)?)(?=$|[\s_.-])/i)?.[1];
  if (version) return `PHP ${version.replaceAll('_', '.')}`;
  const compactVersion = name.match(/^php(\d)(\d{1,2})$/i);
  if (compactVersion) return `PHP ${compactVersion[1]}.${compactVersion[2]}`;
  return name.length > 18 ? `${name.slice(0, 17)}…` : name;
};

snekbox.makeEl = (tag, className, text) => {
  const el = document.createElement(tag);
  if (className) el.className = className;
  if (text !== undefined && text !== null) el.textContent = String(text);
  return el;
};

snekbox.button = (label, action, disabled = false, variant = '') => {
  const item = document.createElement('button');
  item.className = 'button' + (variant ? ' button--' + variant : '');
  item.type = 'button';
  item.textContent = label;
  item.disabled = Boolean(disabled);
  if (typeof action === 'function') item.addEventListener('click', action);
  return item;
};

snekbox.invokeData = async action => {
  try {
    const result = await action();
    if (!result || !result.ok) {
      snekbox.showNotice(result?.error || 'Thao tác thất bại.', true);
      snekbox.toast?.(result?.error || 'Thao tác thất bại.', 'error');
      return null;
    }
    return result.data;
  } catch (err) {
    snekbox.showNotice(err.message, true);
    snekbox.toast?.(err.message, 'error');
    return null;
  }
};

snekbox.request = async (action, success) => {
  const data = await snekbox.invokeData(action);
  if (data !== null) {
    if (success) {
      snekbox.showNotice(success, false);
      snekbox.toast?.(success, 'success');
    }
  }
  return data;
};

snekbox.openSiteWebsite = async (name, admin = false) => {
  const opened = await snekbox.request(() => window.api.openSiteWebsite(name, admin));
  if (opened && !admin) await window.api.projectMarkOpened(name);
  return opened;
};

snekbox.mutate = async (action, message) => {
  snekbox.state.pending = true;
  snekbox.showNotice('');
  try {
    const result = await action();
    if (!result || !result.ok) {
      snekbox.showNotice(result?.error || 'Thao tác thất bại.', true);
      snekbox.toast?.(result?.error || 'Thao tác thất bại.', 'error');
      return null;
    }
    const fresh = await window.api.state();
    if (fresh?.ok) snekbox.renderAll?.(fresh.data);
    if (message) {
      snekbox.showNotice(message, false);
      snekbox.toast?.(message, 'success');
    }
    return result.data;
  } catch (err) {
    snekbox.showNotice(err.message, true);
    snekbox.toast?.(err.message, 'error');
    return null;
  } finally {
    snekbox.state.pending = false;
  }
};

const systemTheme = window.matchMedia?.('(prefers-color-scheme: light)');

snekbox.applyTheme = theme => {
  const root = document.documentElement;
  const preference = ['light', 'dark', 'system'].includes(theme) ? theme : 'dark';
  snekbox.state.themePreference = preference;
  let effective = preference;
  if (effective === 'system') {
    effective = systemTheme?.matches ? 'light' : 'dark';
  }
  root.setAttribute('data-theme', effective);
  const toggleBtn = document.querySelector('#theme-toggle-btn');
  if (toggleBtn) {
    toggleBtn.textContent = effective === 'light' ? '☾' : '☀';
    toggleBtn.title = effective === 'light' ? 'Chuyển Dark Mode' : 'Chuyển Light Mode';
    toggleBtn.setAttribute('aria-label', toggleBtn.title);
  }
};

systemTheme?.addEventListener('change', () => {
  if (snekbox.state.themePreference === 'system') snekbox.applyTheme('system');
});

snekbox.applyCompact = enabled => {
  document.documentElement.setAttribute('data-compact', enabled ? 'true' : 'false');
};

snekbox.applySidebarCollapsed = collapsed => {
  document.body.setAttribute('data-sidebar', collapsed ? 'collapsed' : 'expanded');
  const toggle = document.querySelector('#sidebar-collapse-btn');
  if (toggle) {
    toggle.setAttribute('aria-expanded', String(!collapsed));
    toggle.title = collapsed ? 'Mở rộng sidebar' : 'Thu gọn sidebar';
    toggle.textContent = collapsed ? '»' : '«';
  }
};

snekbox.askAi = prompt => {
  if (!prompt) return;
  if (typeof snekbox.modules?.assistant?.ask === 'function') {
    snekbox.modules.assistant.ask(prompt);
  }
};

snekbox.modules = snekbox.modules || {};
