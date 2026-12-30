(() => {
  if (window.__TAURI__?.core?.invoke || !/^https?:$/.test(location.protocol)) return;

  const copy = value => structuredClone(value);
  const ago = minutes => new Date(Date.now() - minutes * 60000).toISOString();
  const gb = 1024 ** 3;
  const settings = {
    apachePort: 80, apacheSslPort: 443, mysqlPort: 3306, databaseServer: 'mariadb',
    phpRuntime: 'php84', mysqlVersion: 'mysql84', nodeVersion: 'node22', tld: 'test',
    theme: 'dark', lastView: 'dashboard', defaultEditor: 'vscode', backupRetention: 10,
    httpsAllSites: true, compactMode: false, sidebarCollapsed: false, closeToTray: true
  };
  try {
    const saved = JSON.parse(localStorage.getItem('snekbox:preview-settings') || '{}');
    for (const key of ['theme', 'compactMode', 'sidebarCollapsed']) {
      if (Object.hasOwn(saved, key)) settings[key] = saved[key];
    }
  } catch {}

  const services = [
    { id: 'apache', name: 'Apache 2.4', version: '2.4.62', type: 'service', kind: 'server', state: 'running', installed: true, pid: 4280 },
    { id: 'nginx', port: '8088', name: 'Nginx', version: '1.26.2', type: 'service', kind: 'server', state: 'running', installed: true, pid: 6140 },
    { id: 'mariadb', name: 'MariaDB 11.4', version: '11.4.4', type: 'service', kind: 'database', state: 'running', installed: true, pid: 5192 },
    { id: 'mailpit', port: 8025, name: 'Mailpit', version: '1.21', type: 'service', kind: 'mail', state: 'stopped', installed: true },
    { id: 'redis', port: 6379, name: 'Redis', version: '7.4', type: 'service', kind: 'cache', state: 'missing', installed: false, format: 'zip' },
    { id: 'php84', name: 'PHP 8.4', version: '8.4.2', type: 'runtime', kind: 'php', state: 'stopped', installed: true },
    { id: 'php83', name: 'PHP 8.3', version: '8.3.15', type: 'runtime', kind: 'php', state: 'stopped', installed: true },
    { id: 'node22', name: 'Node.js 22', version: '22.12', type: 'runtime', kind: 'node', state: 'stopped', installed: true },
    { id: 'composer', name: 'Composer', version: '2.8', type: 'tool', kind: 'tool', state: 'stopped', installed: true }
  ];
  const sites = [
    { name: 'demo-shop', type: 'nasani', php: 'php84', tag: 'Đang thiết kế', color: '#7c6cf0', note: 'Website bán hàng — dữ liệu xem trước.' },
    { name: 'company-web', type: 'php', php: 'php83', tag: 'Khách hàng', color: '#38bdf8', note: 'Website giới thiệu doanh nghiệp.' },
    { name: 'booking-app', type: 'laravel', php: 'php84', tag: 'Nội bộ', color: '#34d399', note: 'Ứng dụng đặt lịch hẹn.' },
    { name: 'blog-demo', type: 'wordpress', php: 'php83', tag: '', color: '#f59e0b', note: '' }
  ].map((site, index) => ({
    ...site, host: `${site.name}.test`, directory: `C:/SnekBox/www/${site.name}`,
    dbName: site.name.replaceAll('-', '_'), https: true, enabled: index !== 3,
    lastOpenedAt: ago(index * 80 + 5), adminPath: '/admin', archived: false
  }));
  const databases = [
    ...sites.map((site, index) => ({ name: site.dbName, tables: 24 + index * 8, tableCount: 24 + index * 8, sizeBytes: (index + 1) * 18 * 1024 ** 2, isSystem: false })),
    { name: '26t11_shop_a', tables: 19, tableCount: 19, sizeBytes: 12 * 1024 ** 2, isSystem: false },
    { name: '26t11_shop_b', tables: 22, tableCount: 22, sizeBytes: 16 * 1024 ** 2, isSystem: false },
    { name: '26t12_datthanhdan_18235', tables: 32, tableCount: 32, sizeBytes: 28 * 1024 ** 2, isSystem: false },
    { name: '26t12_erainvest_2129526', tables: 27, tableCount: 27, sizeBytes: 24 * 1024 ** 2, isSystem: false },
    { name: '26t12_thanhcong_2029226', tables: 35, tableCount: 35, sizeBytes: 31 * 1024 ** 2, isSystem: false },
    { name: 'amybra', tables: 14, tableCount: 14, sizeBytes: 9 * 1024 ** 2, isSystem: false }
  ];
  const health = { results: [
    { ok: true, title: 'Apache', detail: 'Cổng 80 và 443 sẵn sàng (mẫu).' },
    { ok: true, title: 'MariaDB', detail: 'Kết nối database thành công (mẫu).' },
    { ok: true, title: 'PHP Runtime', detail: 'PHP 8.4 và các extension sẵn sàng (mẫu).' },
    { ok: true, title: 'HTTPS', detail: 'Chứng chỉ cho các tên miền .test (mẫu).' }
  ] };
  const activity = [
    { title: 'Mở dự án demo-shop', message: 'Mở dự án demo-shop', detail: 'PHP 8.4 · HTTPS', at: ago(5), type: 'site' },
    { title: 'Sao lưu company-web', message: 'Sao lưu company-web', detail: 'Source và database · 86 MB', at: ago(30), type: 'backup' }
  ];
  const backups = sites.slice(0, 2).map((site, index) => ({
    id: `preview-backup-${index}`, project: site.name, type: 'full', file: `${site.name}-demo.zip`,
    sizeBytes: (86 + index * 12) * 1024 ** 2, createdAt: ago(30 + index * 60)
  }));
  const git = { gitAvailable: true, isRepo: true, branch: 'main', ahead: 1, behind: 0, files: [
    { path: 'assets/css/style.css', status: 'M' }, { path: 'src/Views/templates/home/index.blade.php', status: 'M' }
  ] };
  const env = site => `APP_NAME=${site.name}\nAPP_ENV=local\nAPP_URL=https://${site.host}\nDB_HOST=127.0.0.1\nDB_PORT=3306\nDB_DATABASE=${site.dbName}\nDB_USERNAME=root\nDB_PASSWORD=\n`;
  const snapshot = () => ({ settings, services, sites, health, registryErrors: [], mysqlVersions: ['mysql84'], vipActive: true, vipMode: 'preview' });
  const events = new Map();
  const emit = (name, value) => {
    for (const callback of events.get(name) || []) callback(copy(value));
  };
  const configFiles = new Map([
    ['httpd.conf', 'ServerRoot "C:/SnekBox/bin/apache/apache24"\nListen 80\nServerName localhost:80\n'],
    ['my.ini', '[mysqld]\nport=3306\ncharacter-set-server=utf8mb4\ncollation-server=utf8mb4_unicode_ci\n'],
    ['php.ini', 'memory_limit=512M\nupload_max_filesize=128M\npost_max_size=128M\n']
  ]);
  const serviceLogs = new Map();
  const serviceLogEnds = new Map();
  const serviceLogGenerations = new Map();
  function recordServiceLog(service, message, level = 'INFO') {
    const lines = serviceLogs.get(service.id) || [];
    lines.push(new Date().toISOString().slice(11, 23) + ` [${level}] ` + message);
    serviceLogs.set(service.id, lines.slice(-200));
    serviceLogEnds.set(service.id, (serviceLogEnds.get(service.id) || 0) + 1);
  }
  for (const service of services.filter(item => item.installed && item.type === 'service')) {
    if (service.id === 'apache') {
      recordServiceLog(service, 'Apache/2.4.62 configured on port 80 and 443.', 'INFO');
      recordServiceLog(service, 'Slow FastCGI response on demo-shop.test (620ms).', 'WARN');
    } else if (service.id === 'nginx') {
      recordServiceLog(service, 'start worker processes on 127.0.0.1:8088.', 'INFO');
      recordServiceLog(service, 'upstream timed out while reading response header.', 'ERROR');
    } else if (service.id === 'mariadb') {
      recordServiceLog(service, 'mariadbd: ready for connections. Port: 3306.', 'INFO');
      recordServiceLog(service, 'Aborted connection 12 to db: demo_shop.', 'WARN');
    } else if (service.id === 'mailpit') {
      recordServiceLog(service, 'Mailpit stopped (Web :8025, SMTP :1025).', 'INFO');
    } else {
      recordServiceLog(service, service.state === 'running' ? 'Dịch vụ sẵn sàng.' : 'Đã dừng dịch vụ.', 'INFO');
    }
  }
  const handlers = {
    state: snapshot,
    refreshPhpRuntimes: snapshot,
    windowVisible: () => true,
    saveLastView: view => { settings.lastView = view; return true; },
    health: () => health,
    sites: () => sites,
    setSettings: value => {
      Object.assign(settings, value);
      try {
        localStorage.setItem('snekbox:preview-settings', JSON.stringify({ theme: settings.theme, compactMode: settings.compactMode, sidebarCollapsed: settings.sidebarCollapsed }));
      } catch {}
      return settings;
    },
    start: id => {
      const service = services.find(item => item.id === id);
      if (service?.installed) { service.state = 'running'; recordServiceLog(service, 'Dịch vụ sẵn sàng.'); }
      return snapshot();
    },
    stop: id => {
      const service = services.find(item => item.id === id);
      if (service?.installed) { service.state = 'stopped'; recordServiceLog(service, 'Đã dừng dịch vụ.'); }
      return snapshot();
    },
    restart: id => { handlers.stop(id); return handlers.start(id); },
    startAll: () => { services.filter(item => item.type === 'service' && item.installed).forEach(item => { handlers.start(item.id); }); return snapshot(); },
    stopAll: () => { services.filter(item => item.type === 'service' && item.installed).forEach(item => { handlers.stop(item.id); }); return snapshot(); },
    projectDetail: name => {
      const site = sites.find(item => item.name === name);
      if (!site) throw new Error('Không tìm thấy dự án mẫu.');
      return { site, sizeBytes: 286 * 1024 ** 2, env: { content: env(site) }, tables: ['table_product', 'table_news', 'table_photo', 'table_static', 'table_setting'], gitStatus: git, backups: backups.filter(item => item.project === name) };
    },
    projectMarkOpened: name => { const site = sites.find(item => item.name === name); if (site) site.lastOpenedAt = ago(0); return true; },
    projectEnvRead: name => ({ content: env(sites.find(item => item.name === name) || sites[0]) }),
    projectLogsRead: () => ({ groups: [], unattributed: [], cursors: {} }),
    telemetrySystem: () => ({ cpu: { cores: 8, percent: 12 }, ram: { percent: 38, usedBytes: 6.1 * gb, totalBytes: 16 * gb }, disk: { percent: 44, freeBytes: 280 * gb, totalBytes: 500 * gb } }),
    telemetryStorage: () => ({ wwwBytes: 1.2 * gb, databaseBytes: 0.38 * gb }),
    telemetryServices: () => Object.fromEntries(services.map(service => [service.id, {
      pid: service.state === 'running' ? (service.pid || 4000) : null,
      cpuPercent: service.state === 'running' ? (service.id === 'mariadb' ? 4.8 : service.id === 'nginx' ? 1.2 : 2.4) : 0,
      ramBytes: service.state === 'running' ? (service.id === 'mariadb' ? 148 : service.id === 'nginx' ? 24 : 84) * 1024 ** 2 : 0,
      uptimeSec: service.state === 'running' ? (service.id === 'mariadb' ? 5400 : service.id === 'nginx' ? 1820 : 3600) : 0
    }])),
    configRead: key => ({ key, content: configFiles.get(key) || `# ${key}\n` }),
    configWrite: (key, content) => { configFiles.set(key, String(content || '')); return { saved: true, key }; },
    telemetryPorts: () => [{ port: 80, pid: 4280, processName: 'httpd.exe' }, { port: 3306, pid: 5192, processName: 'mariadbd.exe' }],
    activityList: () => activity,
    activityClear: () => { activity.splice(0); return []; },
    jobsList: () => [{ id: 'preview-job', type: 'backup', project: 'company-web', label: 'Sao lưu mẫu', status: 'completed', finishedAt: ago(30) }],
    jobsLogs: () => ['[PREVIEW] Sao lưu mẫu hoàn tất. Không chạy tác vụ thật.'],
    jobsClear: () => [],
    databases: () => databases.map(item => item.name),
    databasesDetailed: () => databases,
    databaseExists: name => databases.some(item => item.name === name),
    databaseHistory: () => [],
    backupList: () => backups,
    backupRestorePreview: ({ id, targetMode, targetName }) => {
      const backup = backups.find(item => item.id === id);
      if (!backup) throw new Error('Không tìm thấy bản sao lưu mẫu.');
      const site = sites.find(item => item.name === backup.project);
      const original = targetMode === 'original';
      const project = original ? site.name : targetName;
      return {
        id, project, directory: original ? site.directory : `C:/SnekBox/www/${project}`,
        originalDirectory: site.directory, sourceFiles: 18, replacedFiles: original ? 12 : 0,
        newFiles: original ? 6 : 18, database: original ? site.dbName : `${project}_restored`,
        databaseExists: original, endpoint: '127.0.0.1:3306'
      };
    },
    replaceDomainPreview: (database, oldDomain, newDomain) => ({
      database, endpoint: '127.0.0.1:3306', oldDomain, newDomain, totalRows: 0,
      skippedSerialized: 0, matches: []
    }),
    backupScheduleGet: () => ({ items: [{ project: 'demo-shop', type: 'full', enabled: true, intervalHours: 24, retention: 10, lastSuccessAt: ago(30), nextRunAt: new Date(Date.now() + 3600000).toISOString() }], needsProjectSelection: false }),
    logs: (id, count = 100) => (serviceLogs.get(id) || []).slice(-count),
    logsSince: (id, cursor, count) => {
      const lines = serviceLogs.get(id) || [];
      const end = serviceLogEnds.get(id) || 0;
      const start = end - lines.length;
      const generation = serviceLogGenerations.get(id) ?? null;
      const reset = Boolean(cursor && cursor.generation !== generation);
      const offset = Math.max(reset ? start : cursor?.offset ?? start, end - count);
      return {
        lines: lines.slice(Math.max(0, offset - start)),
        cursor: { offset: end, generation },
        skipped: Boolean(cursor && !reset && cursor.offset < Math.max(start, offset)),
        reset
      };
    },
    clearLogs: id => {
      serviceLogs.delete(id);
      serviceLogGenerations.set(id, (serviceLogGenerations.get(id) ?? 0) + 1);
      return true;
    },
    nodeVersions: () => ['node22', 'node20'],
    phpExtensionsList: phpId => ({ phpId, extensions: ['curl', 'mbstring', 'mysqli', 'pdo_mysql', 'openssl', 'gd', 'zip', 'intl'].map(name => ({ name, installed: true, enabled: true })) }),
    phpExtensionsSet: () => true,
    gitStatus: () => git,
    gitBranches: () => [{ name: 'main', current: true }, { name: 'develop', current: false }],
    gitLog: () => [{ hash: 'a12bc34', author: 'Demo', subject: 'Cập nhật giao diện trang chủ', date: 'Hôm nay' }, { hash: 'b56de78', author: 'Demo', subject: 'Bổ sung giao diện responsive', date: 'Hôm qua' }],
    gitDiff: () => 'diff --git a/assets/css/style.css b/assets/css/style.css\n--- a/assets/css/style.css\n+++ b/assets/css/style.css\n@@ -1 +1 @@\n-.page { padding: 16px; }\n+.page { padding: 24px; }',
    scaffoldInfo: (destinationRoot = 'C:/SnekBox/www', sourceRoot = destinationRoot) => ({
      www: destinationRoot, sourceRoot: sourceRoot || destinationRoot,
      currentMonth: '26t12', parents: ['26t12'],
      mysqlPort: settings.mysqlPort, apachePort: settings.apachePort, apacheSslPort: settings.apacheSslPort,
      tld: settings.tld, httpsAllSites: settings.httpsAllSites, randomKey: 'preview-only',
      sources: { folders: [{ label: 'Dự án mẫu', path: (sourceRoot || destinationRoot) + '/demo-shop' }], zips: [], sqlSamples: [] }
    }),
    scaffoldPreview: ({ destinationRoot, parent, projectName }) => [
      destinationRoot, parent,
      projectName.normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/[đĐ]/g, 'd').toLowerCase()
        .replace(/[^a-z0-9_-]+/g, '_').replace(/_+/g, '_').replace(/^_+|_+$/g, '')
    ].filter(Boolean).join('/'),
    scaffoldEnvTemplate: () => env(sites[0]),
    presetsList: () => [],
    deployProfilesList: () => [],
    deployHistory: () => [],
    deploySessions: () => [],
    termCommandsGet: () => ({ global: ['php -v', 'composer install', 'npm run dev'], history: [] }),
    termCreate: value => {
      setTimeout(() => emit('onTerminalOutput', { id: value.id, data: 'SnekBox — Terminal xem trước\r\nLệnh chỉ được mô phỏng.\r\nPS C:\\SnekBox\\www> ' }), 80);
      return { id: value.id };
    },
    termWrite: (id, data) => { emit('onTerminalOutput', { id, data: `${data}\r\n[PREVIEW] Không thực thi lệnh trên máy.\r\nPS C:\\SnekBox\\www> ` }); return true; },
    termClose: () => true,
    assistantConfigGet: () => ({ provider: 'openai', model: 'preview', apiKey: '', enabled: false }),
    assistantChat: () => ({ message: 'Đây là bản xem trước giao diện. Bạn có thể chỉnh bố cục, màu sắc và nội dung; AI thật chưa được kết nối.' }),
    multilangDatabases: () => ({ databases: databases.map(item => item.name), endpoint: '127.0.0.1:3306' }),
    multilangScan: ({ database, sourceLang }) => ({
      database, sourceLang, endpoint: '127.0.0.1:3306', source: 'sql_fallback',
      warning: 'Đây là dữ liệu mẫu. Mở SnekBox Desktop để quét và ghi vào DB thật.', tables: []
    }),
    nasaniReportsList: () => [],
    nasaniBatchStatus: () => ({ running: false, items: [] }),
    workspaceInfo: () => ({ root: 'C:/SnekBox', layout: 'v2', writable: true, detectedV1: false, hybridConflict: false }),
    storageOverview: () => ['www', 'database', 'services', 'config', 'backups', 'logs', 'tmp', 'downloads'].map((id, index) => ({ id, name: id, path: `C:/SnekBox/${id}`, exists: true, bytes: (index + 1) * 24 * 1024 ** 2, reclaimableBytes: 0 })),
    migrationStatus: () => ({ running: false })
  };

  for (const name of Object.keys(window.api)) {
    if (name.startsWith('on')) {
      window.api[name] = callback => {
        if (!events.has(name)) events.set(name, new Set());
        events.get(name).add(callback);
        return () => events.get(name).delete(callback);
      };
    } else {
      window.api[name] = async (...args) => {
        if (!Object.hasOwn(handlers, name)) return { ok: false, error: 'Bản xem trước chỉ mô phỏng giao diện. Thao tác này cần ứng dụng desktop.' };
        try { return { ok: true, data: copy(await handlers[name](...args)) }; }
        catch (error) { return { ok: false, error: error.message }; }
      };
    }
  }

  document.title = 'SnekBox — Xem trước giao diện';
  const banner = document.createElement('div');
  banner.className = 'preview-banner';
  banner.setAttribute('role', 'status');
  const label = document.createElement('span');
  label.className = 'preview-banner__label';
  label.textContent = 'Xem trước giao diện · Dữ liệu mẫu';
  const reset = document.createElement('button');
  reset.className = 'preview-banner__reset';
  reset.type = 'button';
  reset.textContent = 'Đặt lại bản xem trước';
  reset.addEventListener('click', () => {
    try { localStorage.removeItem('snekbox:preview-settings'); } catch {}
    location.reload();
  });
  banner.append(label, reset);
  document.body.prepend(banner);
  document.body.classList.add('preview-mode');
})();
