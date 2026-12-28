export const serviceState = s => {
  if (!s) return 'missing';
  if (!s.installed) return 'missing';
  if (s.type === 'runtime') return 'runtime';
  return s.state || 'stopped';
};

export const portOf = (s, settings = {}) => {
  if (!s) return null;
  if (s.id === 'apache') return Number(settings.apachePort) || null;
  if (s.id === 'mysql' || s.id === 'mariadb') return Number(settings.mysqlPort) || null;
  const raw = s.port;
  if (raw === null || raw === undefined || raw === '') return null;
  const parsed = Number(raw);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : null;
};

export const secondaryPortOf = s => {
  if (s?.id === 'mailpit') return 'SMTP :1025';
  return '';
};

export const configKeyOf = (s, settings = {}) => {
  if (!s) return null;
  if (s.id === 'apache') return 'httpd.conf';
  if ((s.id === 'mysql' || s.id === 'mariadb') && s.id === settings.databaseServer) return 'my.ini';
  if (s.type === 'runtime' && s.kind === 'php' && s.id === settings.phpRuntime) return 'php.ini';
  return null;
};

export const selectDashboardServices = (services = [], settings = {}) => {
  const dbServer = settings.databaseServer;
  const phpRuntime = settings.phpRuntime;
  return services.filter(s => {
    if (!s) return false;
    if (s.type === 'service') {
      if (!s.installed) return false;
      if ((s.id === 'mysql' || s.id === 'mariadb') && s.id !== dbServer) {
        return s.state === 'running';
      }
      return true;
    }
    if (s.type === 'runtime' && s.installed) {
      if (s.kind === 'php') return s.id === phpRuntime;
      return s.kind === 'node';
    }
    return false;
  });
};

export const countServiceScope = (runnable = [], settings = {}) => {
  const dbServer = settings.databaseServer;
  const running = runnable.filter(s => s.state === 'running').length;
  const eligible = runnable.filter(s => {
    if (s.state === 'running') return true;
    if (!s.installed) return false;
    if (s.id === 'mysql' || s.id === 'mariadb') return s.id === dbServer;
    return true;
  }).length;
  return { running, total: eligible };
};

export const computeCpuPercent = (curr, prev, nowMs, cores) => {
  if (!curr) return null;
  if (typeof curr.cpuPercent === 'number' && Number.isFinite(curr.cpuPercent)) {
    return Math.min(100, Math.max(0, curr.cpuPercent));
  }
  if (!prev || !curr.pid || prev.pid !== curr.pid) return null;
  if (curr.cpuSec == null || prev.cpuSec == null) return null;
  if (typeof nowMs !== 'number' || typeof prev.now !== 'number' || nowMs <= prev.now) return null;
  const cpuCount = Math.max(1, Number(cores) || 1);
  const delta = ((curr.cpuSec - prev.cpuSec) * 100000) / (nowMs - prev.now) / cpuCount;
  if (!Number.isFinite(delta)) return null;
  return Math.min(100, Math.max(0, delta));
};

export const parseLogLine = raw => {
  const text = String(raw ?? '');
  let time = '—';
  let rest = text;

  const isoMatch = rest.match(/^\[?(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?Z?)\]?\s*/);
  if (isoMatch) {
    time = isoMatch[1].replace('T', ' ').replace(/Z$/, '');
    if (time.length > 19) time = time.slice(11, 23);
    else time = time.slice(11, 19);
    rest = rest.slice(isoMatch[0].length);
  } else {
    const shortMatch = rest.match(/^\[?(\d{2}:\d{2}:\d{2}(?:\.\d{1,3})?)\]?\s*/);
    if (shortMatch) {
      time = shortMatch[1];
      rest = rest.slice(shortMatch[0].length);
    } else {
      const apacheMatch = rest.match(/^\[(?:[A-Za-z]{3}\s+){2}\d{1,2}\s+(\d{2}:\d{2}:\d{2})(?:\.\d+)?\s+\d{4}\]\s*/);
      if (apacheMatch) {
        time = apacheMatch[1];
        rest = rest.slice(apacheMatch[0].length);
      }
    }
  }

  let level = 'info';
  if (/error|fatal|fail|exception|\bcrit\b|\bemerg\b/i.test(text)) {
    level = 'error';
  } else if (/warn|deprecated/i.test(text)) {
    level = 'warn';
  }

  const levelPrefix = rest.match(/^\[(?:INFO|WARN|WARNING|ERROR|ERR|FATAL|NOTICE|DEBUG|CRIT|EMERG|ALERT)(?::[^\]]+)?\]\s*/i);
  if (levelPrefix) {
    const tag = levelPrefix[0].toLowerCase();
    if (/error|err|fatal|crit|emerg|alert/.test(tag)) level = 'error';
    else if (/warn/.test(tag)) level = 'warn';
    else level = 'info';
    rest = rest.slice(levelPrefix[0].length);
  }

  const body = rest.trim() ? rest : text;
  return { time, level, body };
};

export const mergeLogTail = (prevTail = [], nextTail = []) => {
  const prev = Array.isArray(prevTail) ? prevTail : [];
  const next = Array.isArray(nextTail) ? nextTail : [];
  let overlap = Math.min(prev.length, next.length);
  while (overlap > 0 && !prev.slice(-overlap).every((val, idx) => val === next[idx])) {
    overlap--;
  }
  return next.slice(overlap);
};

export const buildLogTabs = (runnable = [], settings = {}, activeSource = 'all') => {
  const priority = new Set(['apache', 'nginx', settings.databaseServer, activeSource]);
  const seen = new Set();
  const middle = [];
  for (const s of runnable) {
    if (!s || seen.has(s.id)) continue;
    if (!s.installed && s.id !== activeSource) continue;
    if (priority.has(s.id)) {
      seen.add(s.id);
      middle.push([s.id, s.name]);
    }
  }
  return [['all', 'Tất cả'], ...middle, ['errors', 'Lỗi']];
};
