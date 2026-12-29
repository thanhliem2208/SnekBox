(() => {
  const snekbox = window.SnekBox;
  let lastStorageAt = 0;
  let activeFeed = 'alerts';
  let activityRevision = 0;
  let jobsRevision = 0;
  let runningJobIds = new Set();
  let forceMetrics = false;
  const metricsPoller = snekbox.createPoller(() => {
    const force = forceMetrics;
    forceMetrics = false;
    return refreshMetrics(force);
  }, 3000);

  function canPollMetrics() {
    return snekbox.state.activeView === 'dashboard' && snekbox.isWindowVisible() &&
      document.querySelector('#dash-resources')?.open === true;
  }

  const JOB_STATUS_LABELS = {
    queued: { text: 'Chờ', cls: 'status--queued' },
    running: { text: 'Chạy', cls: 'status--running' },
    completed: { text: 'Xong', cls: 'status--installed' },
    failed: { text: 'Lỗi', cls: 'status--danger' },
    cancelled: { text: 'Hủy', cls: 'status--stopped' },
    interrupted: { text: 'Dừng giữa', cls: 'status--warning' }
  };

  const JOB_TYPE_LABELS = {
    backup: 'Backup',
    backup_test: 'Test backup',
    deploy: 'Deploy',
    deploy_sync_db: 'Sync DB',
    deploy_rollback: 'Rollback',
    nasani_batch_scan: 'Quét NASANI'
  };

  function setBar(el, percent) {
    if (!el) return;
    const pct = Math.max(0, Math.min(100, Number(percent || 0)));
    el.style.inlineSize = `${pct}%`;
    el.className = 'meter__fill ' + (pct >= 85 ? 'meter__fill--danger' : pct >= 65 ? 'meter__fill--warning' : 'meter__fill--success');
  }

  function switchFeedTab(tab) {
    activeFeed = ['alerts', 'jobs', 'activity'].includes(tab) ? tab : 'alerts';
    document.querySelectorAll('[data-dash-feed]').forEach(btn => {
      const active = btn.dataset.dashFeed === activeFeed;
      btn.classList.toggle('dash-feed-tab--active', active);
      btn.setAttribute('aria-selected', String(active));
    });
    const panes = {
      alerts: document.querySelector('#dash-feed-alerts'),
      jobs: document.querySelector('#dash-feed-jobs'),
      activity: document.querySelector('#dash-feed-activity')
    };
    Object.entries(panes).forEach(([k, el]) => {
      if (el) el.hidden = k !== activeFeed;
    });
    const aiBtn = document.querySelector('#dash-ask-ai');
    const clearJobsBtn = document.querySelector('#dash-jobs-clear');
    const clearActBtn = document.querySelector('#dash-clear-activity');
    if (aiBtn) aiBtn.hidden = activeFeed !== 'alerts';
    if (clearJobsBtn) clearJobsBtn.hidden = activeFeed !== 'jobs';
    if (clearActBtn) clearActBtn.hidden = activeFeed !== 'activity';
  }

  function renderJobs(items = []) {
    const list = document.querySelector('#dash-jobs-list');
    const countEl = document.querySelector('#dash-jobs-count');
    if (!list) return;
    const jobs = Array.isArray(items) ? items : [];
    const activeCount = jobs.filter(j => j.status === 'running' || j.status === 'queued').length;
    if (countEl) {
      countEl.textContent = String(activeCount || jobs.length);
      countEl.hidden = !jobs.length;
    }
    if (!jobs.length) {
      const li = snekbox.makeEl('li', 'dash-empty');
      li.append(snekbox.makeEl('span', 'dash-empty__text', 'Chưa có tác vụ'));
      list.replaceChildren(li);
      return;
    }

    list.replaceChildren(...jobs.slice(0, 15).map(job => {
      const li = snekbox.makeEl('li', 'job-row');
      const top = snekbox.makeEl('div', 'job-row__top');
      const info = snekbox.makeEl('div', 'job-row__info');
      const cancelling = Boolean(job.cancelRequestedAt) && (job.status === 'queued' || job.status === 'running');
      const stInfo = cancelling
        ? { text: 'Đang hủy', cls: 'status--warning' }
        : JOB_STATUS_LABELS[job.status] || { text: job.status, cls: '' };
      info.append(
        snekbox.makeEl('span', 'tag-badge tag-badge--accent', JOB_TYPE_LABELS[job.type] || job.type),
        snekbox.makeEl('strong', 'job-row__title', job.project || job.label || job.id),
        snekbox.makeEl('span', `status ${stInfo.cls}`, stInfo.text)
      );

      const actions = snekbox.makeEl('div', 'job-row__actions');
      actions.append(snekbox.button('Log', async () => {
        const logs = await snekbox.invokeData(() => window.api.jobsLogs(job.id));
        if (!logs) return;
        snekbox.modal.openDetailReport({
          title: `Tác vụ: ${job.label || job.id}`,
          rows: [
            { label: 'Loại', value: JOB_TYPE_LABELS[job.type] || job.type },
            { label: 'Dự án', value: job.project || '—' },
            { label: 'Trạng thái', value: stInfo.text },
            { label: 'Bắt đầu', value: job.startedAt ? snekbox.timeAgo(job.startedAt) : '—' }
          ],
          logText: logs.length ? logs.join('\n') : 'Trống.'
        });
      }, false, 'quiet'));

      if (!cancelling && job.cancellable && (job.status === 'queued' || job.status === 'running')) {
        actions.append(snekbox.button('Hủy', async () => {
          await snekbox.request(() => window.api.jobsCancel(job.id), 'Đã gửi yêu cầu hủy.');
          refreshJobs();
        }, false, 'danger'));
      }

      if ((job.status === 'interrupted' || job.status === 'failed') && job.requiresConfirmToRetry) {
        actions.append(snekbox.button('Mở lại', () => {
          if (job.project) snekbox.modules.deploy?.openForSite(job.project);
          else snekbox.showView('deploy');
        }, false, 'compact'));
      }

      top.append(info, actions);
      li.append(top);

      if (job.status === 'running' || job.status === 'queued') {
        const prog = snekbox.makeEl('div', 'job-row__progress');
        const bar = snekbox.makeEl('progress', 'job-row__bar');
        bar.max = 100;
        bar.value = Number(job.progress?.percent || 0);
        const pct = snekbox.makeEl('span', 'job-row__pct', `${Number(job.progress?.percent || 0)}%`);
        prog.append(bar, pct);
        li.append(prog);
      } else if (job.finishedAt) {
        li.append(snekbox.makeEl('span', 'job-row__meta', snekbox.timeAgo(job.finishedAt)));
      }

      if (job.error) {
        li.append(snekbox.makeEl('p', 'job-row__error', job.error));
      }

      return li;
    }));
  }

  function applyJobs(items, fromEvent = false) {
    const next = new Set((items || []).filter(job => job.status === 'running').map(job => job.id));
    const started = [...next].some(id => !runningJobIds.has(id));
    runningJobIds = next;
    if (snekbox.state.activeView !== 'dashboard' || !snekbox.isWindowVisible()) return;
    renderJobs(items);
    if (fromEvent && started) switchFeedTab('jobs');
  }

  async function refreshJobs() {
    const revision = jobsRevision;
    const res = await window.api.jobsList?.().catch(() => null);
    if (res?.ok && revision === jobsRevision) applyJobs(res.data);
  }

  function renderServiceStrip(data) {
    window.devtoolDashboard?.render?.(data);
  }

  function renderError(message, onRetry) {
    window.devtoolDashboard?.renderError?.(message, onRetry);
  }

  function renderRecentProjects(data) {
    const list = document.querySelector('#dash-recent-projects');
    const countEl = document.querySelector('#dash-projects-count');
    if (!list) return;
    const sites = (data?.sites || []).filter(s => !s.archived);
    if (countEl) countEl.textContent = String(sites.length);
    const ranked = [...sites].sort((a, b) => {
      const ap = snekbox.state.pinnedSites.has(a.name) ? 1 : 0;
      const bp = snekbox.state.pinnedSites.has(b.name) ? 1 : 0;
      if (ap !== bp) return bp - ap;
      return String(b.lastOpenedAt || '').localeCompare(String(a.lastOpenedAt || ''));
    }).slice(0, 6);
    if (!ranked.length) {
      const li = snekbox.makeEl('li', 'dash-empty');
      const btn = snekbox.button('+ Tạo dự án đầu tiên', () => snekbox.modules.scaffold?.open(), false, 'primary');
      li.append(snekbox.makeEl('span', 'dash-empty__text', 'Chưa có dự án'), btn);
      list.replaceChildren(li);
      return;
    }
    list.replaceChildren(...ranked.map(site => {
      const li = snekbox.makeEl('li', 'dash-project-row');
      const main = snekbox.makeEl('div', 'dash-project-row__main');
      const dot = snekbox.makeEl('span', site.enabled !== false ? 'service-pill__dot service-pill__dot--live' : 'service-pill__dot');
      const link = snekbox.makeEl('button', 'dash-project-row__name', `${snekbox.state.pinnedSites.has(site.name) ? '★ ' : ''}${site.host}`);
      link.type = 'button';
      link.addEventListener('click', () => snekbox.modules.projectDetail?.open(site.name));
      const meta = snekbox.makeEl('div', 'dash-project-row__meta');
      meta.append(
        snekbox.makeEl('span', 'tag-badge', site.php || ''),
        snekbox.makeEl('span', 'tag-badge', (site.type || 'php').toUpperCase())
      );
      main.append(dot, link, meta);

      const actions = snekbox.makeEl('div', 'dash-project-row__actions');
      actions.append(snekbox.button('Làm việc', () => snekbox.modules.projects?.openWorkspaceLaunch(site.name), false, 'compact'));
      const openBtn = snekbox.makeEl('button', 'button button--quiet button--compact', '↗');
      openBtn.type = 'button';
      openBtn.title = 'Mở website';
      openBtn.setAttribute('aria-label', `Mở website ${site.host}`);
      openBtn.addEventListener('click', () => {
        const port = site.https ? data.settings.apacheSslPort : data.settings.apachePort;
        const url = `${site.https ? 'https://' : 'http://'}${site.host}:${port}`;
        window.api.projectMarkOpened(site.name);
        snekbox.request(() => window.api.openUrl(url));
      });
      actions.append(openBtn);
      li.append(main, actions);
      return li;
    }));
  }

  async function renderAlerts(data) {
    const list = document.querySelector('#dash-alerts-list');
    const countEl = document.querySelector('#dash-alerts-count');
    if (!list) return;
    const issues = (data?.health?.results || []).filter(r => !r.ok).map(r => ({
      title: r.title,
      detail: r.detail
    }));
    const portsRes = await window.api.telemetryPorts().catch(() => null);
    if (portsRes?.ok && Array.isArray(portsRes.data)) {
      const apacheRunning = data?.services?.find(s => s.id === 'apache')?.state === 'running';
      const dbRunning = data?.services?.find(s => s.id === data.settings.databaseServer)?.state === 'running';
      for (const p of portsRes.data) {
        if (p.port === Number(data?.settings?.apachePort) && apacheRunning) continue;
        if (p.port === Number(data?.settings?.mysqlPort) && dbRunning) continue;
        if ([80, 443, 3306, Number(data?.settings?.apachePort), Number(data?.settings?.mysqlPort)].includes(p.port)) {
          issues.push({
            title: `Cổng ${p.port} bận`,
            detail: `${p.processName || 'PID'} ${p.pid}`
          });
        }
      }
    }
    if (countEl) {
      countEl.textContent = String(issues.length);
      countEl.hidden = !issues.length;
    }
    if (!issues.length) {
      const li = snekbox.makeEl('li', 'dash-empty');
      li.append(
        snekbox.makeEl('span', 'service-pill__dot service-pill__dot--live'),
        snekbox.makeEl('span', 'dash-empty__text', 'Ổn định')
      );
      list.replaceChildren(li);
      return;
    }
    list.replaceChildren(...issues.slice(0, 6).map(issue => {
      const li = snekbox.makeEl('li', 'activity-item');
      const body = snekbox.makeEl('div', 'activity-item__body');
      body.append(
        snekbox.makeEl('strong', 'activity-item__title', issue.title),
        snekbox.makeEl('span', 'activity-item__meta', issue.detail)
      );
      const ask = snekbox.button('AI', () => snekbox.askAi(`Kiểm tra lỗi: ${issue.title} - ${issue.detail}`), false, 'quiet');
      li.append(body, ask);
      return li;
    }));
  }

  async function renderActivity() {
    const list = document.querySelector('#dash-activity-list');
    if (!list || !canShowActivity()) return;
    const revision = ++activityRevision;
    const res = await window.api.activityList(10).catch(() => null);
    if (revision !== activityRevision || !canShowActivity()) return;
    const items = res?.ok ? res.data : [];
    if (!items.length) {
      const li = snekbox.makeEl('li', 'dash-empty');
      li.append(snekbox.makeEl('span', 'dash-empty__text', 'Chưa có hoạt động'));
      list.replaceChildren(li);
      return;
    }
    list.replaceChildren(...items.map(item => {
      const li = snekbox.makeEl('li', 'activity-item');
      const body = snekbox.makeEl('div', 'activity-item__body');
      body.append(
        snekbox.makeEl('strong', 'activity-item__title', item.target || item.action),
        snekbox.makeEl('span', 'activity-item__meta', item.action)
      );
      li.append(body, snekbox.makeEl('span', 'activity-item__time', snekbox.timeAgo(item.at)));
      return li;
    }));
  }

  function canShowActivity() {
    return activeFeed === 'activity' && snekbox.state.activeView === 'dashboard' && snekbox.isWindowVisible();
  }

  async function refreshMetrics(forceStorage = false) {
    if (!snekbox.isWindowVisible() || snekbox.state.activeView !== 'dashboard') return;
    const sysRes = await window.api.telemetrySystem().catch(() => null);
    if (snekbox.state.activeView !== 'dashboard' || !snekbox.isWindowVisible()) return;
    if (!forceStorage && !canPollMetrics()) return;
    if (sysRes?.ok && sysRes.data) {
      const s = sysRes.data;
      document.querySelector('#dash-cpu-cores').textContent = `${s.cpu.cores}c`;
      document.querySelector('#dash-cpu-val').textContent = `${s.cpu.percent}%`;
      setBar(document.querySelector('#dash-cpu-bar'), s.cpu.percent);

      document.querySelector('#dash-ram-pct').textContent = `${s.ram.percent}%`;
      document.querySelector('#dash-ram-val').textContent = snekbox.formatBytes(s.ram.usedBytes);
      document.querySelector('#dash-ram-sub').textContent = `/ ${snekbox.formatBytes(s.ram.totalBytes)}`;
      setBar(document.querySelector('#dash-ram-bar'), s.ram.percent);

      document.querySelector('#dash-disk-pct').textContent = `${s.disk.percent}%`;
      document.querySelector('#dash-disk-val').textContent = snekbox.formatBytes(s.disk.freeBytes);
      document.querySelector('#dash-disk-sub').textContent = `trống`;
      setBar(document.querySelector('#dash-disk-bar'), s.disk.percent);
    }

    if (forceStorage || Date.now() - lastStorageAt > 60000) {
      const stRes = await window.api.telemetryStorage(forceStorage).catch(() => null);
      if (stRes?.ok && stRes.data) {
        lastStorageAt = Date.now();
        const d = stRes.data;
        document.querySelector('#dash-storage-sub').textContent =
          `${d.estimated ? 'Ước tính · ' : ''}www ${snekbox.formatBytes(d.wwwBytes)} · DB ${snekbox.formatBytes(d.databaseBytes)}`;
      }
    }
  }

  async function refresh(forceStorage = false) {
    const data = snekbox.state.current;
    if (!data) return;
    renderServiceStrip(data);
    renderRecentProjects(data);
    const dbCount = snekbox.state.databases.length;
    document.querySelector('#dash-counts-val').textContent = String((data.sites || []).length);
    document.querySelector('#dash-db-count').textContent = `${dbCount} DB`;
    if (forceStorage) {
      forceMetrics = true;
      metricsPoller.wakeOnce();
    }
    await Promise.all([renderAlerts(data), renderActivity(), refreshJobs()]);
  }

  function startPolling() {
    metricsPoller.setEnabled(canPollMetrics());
  }

  function stopPolling() {
    metricsPoller.setEnabled(false);
  }

  function init() {
    document.querySelector('#dash-resources')?.addEventListener('toggle', startPolling);
    document.addEventListener('visibilitychange', startPolling);
    window.addEventListener('snekbox-window-visibility', startPolling);
    function refreshVisibleFeed() {
      if (snekbox.state.activeView !== 'dashboard' || !snekbox.isWindowVisible()) return;
      refreshJobs();
      renderActivity();
    }
    document.addEventListener('visibilitychange', refreshVisibleFeed);
    window.addEventListener('snekbox-window-visibility', refreshVisibleFeed);
    document.querySelector('#dash-refresh-btn')?.addEventListener('click', () => refresh(true));
    document.querySelector('#dash-create-project')?.addEventListener('click', () => snekbox.modules.scaffold?.open());
    document.querySelector('#dash-view-all-sites')?.addEventListener('click', () => snekbox.showView('sites'));
    document.querySelector('#dash-ask-ai')?.addEventListener('click', () => snekbox.askAi('/check'));
    document.querySelectorAll('[data-dash-feed]').forEach(btn => {
      btn.addEventListener('click', () => {
        if (btn.dataset.dashFeed === activeFeed) return;
        switchFeedTab(btn.dataset.dashFeed);
        renderActivity();
      });
    });
    document.querySelector('#dash-jobs-clear')?.addEventListener('click', async () => {
      const revision = jobsRevision;
      const res = await snekbox.invokeData(() => window.api.jobsClear());
      if (res && revision === jobsRevision) applyJobs(res);
    });
    document.querySelector('#dash-clear-activity')?.addEventListener('click', async () => {
      await snekbox.request(() => window.api.activityClear(), 'Đã xóa lịch sử.');
      renderActivity();
    });
    document.querySelectorAll('[data-dash-action]').forEach(btn => {
      btn.addEventListener('click', () => {
        const act = btn.dataset.dashAction;
        if (act === 'scaffold') snekbox.modules.scaffold?.open();
        else if (act === 'phpmyadmin') {
          const port = snekbox.state.current?.settings?.apachePort || 80;
          snekbox.request(() => window.api.openUrl(`http://localhost:${port}/phpmyadmin/`));
        } else {
          snekbox.showView(act);
        }
      });
    });
    window.api.onJobsUpdate?.(items => {
      jobsRevision++;
      applyJobs(items, true);
    });
    switchFeedTab('alerts');
  }

  snekbox.modules.dashboard = { init, refresh, refreshJobs, renderJobs, startPolling, stopPolling, renderServiceStrip, renderError, renderRecentProjects };
})();
