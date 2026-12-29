(() => {
  const snekbox = window.SnekBox;
  const clearing = new Set();
  let paused = false;
  let source = null;
  let lines = [];
  let message = '';
  let cursor = null;
  let version = 0;
  let displayLimit = 0;
  let servicesSignature;
  const poller = snekbox.createPoller(readLogs, 3000);

  function renderLogLines(resetScroll = false) {
    const panel = document.querySelector('#log-panel');
    const countEl = document.querySelector('#log-count');
    const copyBtn = document.querySelector('#log-copy');
    if (!panel) return;
    const query = (document.querySelector('#log-filter')?.value || '').trim().toLowerCase();
    const level = document.querySelector('#log-level')?.value || 'all';
    const filtered = lines.filter(line => {
      if (query && !line.toLowerCase().includes(query)) return false;
      if (level === 'error' && !/error|fatal|exception|fail|errno/i.test(line)) return false;
      if (level === 'warning' && !/warn|notice|deprecated/i.test(line)) return false;
      return true;
    });
    const empty = lines.length ? 'Không có dòng phù hợp với bộ lọc.' : 'Chưa có log.';
    const content = filtered.length ? filtered.join('\n') : message || empty;
    if (panel.textContent !== content) {
      const top = panel.scrollTop;
      const follow = resetScroll || panel.scrollHeight - panel.clientHeight - top <= 4;
      panel.textContent = content;
      panel.scrollTop = follow ? panel.scrollHeight : top;
    }
    const count = query || level !== 'all' ? `${filtered.length}/${lines.length} dòng` : `${lines.length} dòng`;
    if (countEl && countEl.textContent !== count) countEl.textContent = count;
    if (copyBtn) copyBtn.disabled = !filtered.length;
  }

  function loadLogs() {
    version++;
    cursor = null;
    return poller.wakeOnce();
  }

  async function readLogs() {
    if (snekbox.state.activeView !== 'logs' || !snekbox.isWindowVisible()) return;
    const id = document.querySelector('#logs-service')?.value || '';
    const limit = Number(document.querySelector('#log-limit')?.value || 100);
    if (id !== source) {
      source = id;
      cursor = null;
      lines = [];
      message = id ? 'Đang tải nhật ký…' : 'Chưa có dịch vụ để đọc nhật ký.';
      renderLogLines(true);
    }
    if (!id || clearing.has(id)) return;
    if (displayLimit !== limit) {
      displayLimit = limit;
      cursor = null;
    }
    const requestVersion = version;
    const current = cursor;
    const res = await window.api.logsSince(id, current, limit)
      .catch(error => ({ ok: false, error: error.message }));
    if (version !== requestVersion || snekbox.state.activeView !== 'logs' || !snekbox.isWindowVisible()) return;
    if (!res?.ok || !res.data) {
      message = res?.error || 'Không đọc được log.';
      lines = [];
      cursor = null;
      renderLogLines();
      return;
    }
    const { reset, skipped, lines: incoming } = res.data;
    cursor = res.data.cursor;
    if (current && !reset && !skipped && !incoming.length) return;
    lines = [...(current && !reset && !skipped ? lines : []), ...incoming].slice(-limit);
    message = '';
    renderLogLines();
  }

  function populateServices(data) {
    const select = document.querySelector('#logs-service');
    if (!select || !data?.services) return;
    const signature = JSON.stringify(data.services.map(service => [service.id, service.name]));
    if (signature === servicesSignature) return;
    servicesSignature = signature;
    const prev = select.value;
    select.disabled = !data.services.length;
    if (!data.services.length) {
      const opt = snekbox.makeEl('option', 'field__option', '-- Chưa có dịch vụ --');
      opt.value = '';
      opt.disabled = true;
      opt.selected = true;
      select.replaceChildren(opt);
    } else {
      select.replaceChildren(...data.services.map(s => {
        const opt = snekbox.makeEl('option', 'field__option', s.name);
        opt.value = s.id;
        return opt;
      }));
      if (data.services.some(s => s.id === prev)) select.value = prev;
    }
    if (select.value !== prev && snekbox.state.activeView === 'logs') loadLogs();
  }

  function syncPolling() {
    return poller.setEnabled(snekbox.state.activeView === 'logs' && !paused && snekbox.isWindowVisible());
  }

  function openFor(serviceId) {
    const select = document.querySelector('#logs-service');
    if (select && Array.from(select.options).some(option => option.value === serviceId)) select.value = serviceId;
    const sameView = snekbox.state.activeView === 'logs';
    snekbox.showView('logs');
    if (sameView || paused) loadLogs();
  }

  function init() {
    document.querySelector('#logs-service')?.addEventListener('change', loadLogs);
    document.querySelector('#log-filter')?.addEventListener('input', () => renderLogLines());
    document.querySelector('#log-level')?.addEventListener('change', () => renderLogLines());
    document.querySelector('#log-limit')?.addEventListener('change', loadLogs);
    document.querySelector('#refresh-logs')?.addEventListener('click', loadLogs);
    document.querySelector('#open-logs')?.addEventListener('click', () => snekbox.request(() => window.api.openPath('logs')));
    document.addEventListener('visibilitychange', syncPolling);
    window.addEventListener('snekbox-window-visibility', syncPolling);
    document.querySelector('#log-pause')?.addEventListener('click', event => {
      paused = !paused;
      if (paused) version++;
      event.currentTarget.textContent = paused ? 'Tiếp tục' : 'Tạm dừng';
      const statusEl = document.querySelector('#log-status');
      if (statusEl) {
        statusEl.textContent = paused ? 'Đã tạm dừng' : 'Trực tiếp';
        statusEl.className = `status ${paused ? 'status--installed' : 'status--running'}`;
      }
      syncPolling();
    });
    document.querySelector('#clear-logs')?.addEventListener('click', () => {
      const select = document.querySelector('#logs-service');
      const id = select?.value;
      if (!id || clearing.has(id)) return;
      const name = select.selectedOptions[0].textContent;
      snekbox.modal.confirmAction({
        title: `Xóa nhật ký ${name}`,
        description: 'Nội dung nhật ký của dịch vụ này sẽ bị xóa khỏi tệp nhật ký.',
        confirmLabel: 'Xóa nhật ký',
        danger: true,
        onConfirm: async () => {
          clearing.add(id);
          version++;
          try {
            await snekbox.request(() => window.api.clearLogs(id), `Đã xóa nhật ký ${name}.`);
          } finally {
            clearing.delete(id);
            if (select.value === id) loadLogs();
          }
        }
      });
    });
    document.querySelector('#log-copy')?.addEventListener('click', async () => {
      const text = document.querySelector('#log-panel')?.textContent || '';
      if (!text) return;
      try {
        await navigator.clipboard.writeText(text);
        snekbox.toast('Đã sao chép nhật ký.', 'success');
      } catch {
        snekbox.toast('Không thể sao chép. Bạn có thể chọn và sao chép trực tiếp trong khung nhật ký.', 'error');
      }
    });
    document.querySelector('#log-ask-ai')?.addEventListener('click', () => {
      const id = document.querySelector('#logs-service')?.value;
      if (id) snekbox.askAi(`/explain ${id}`);
    });
  }

  snekbox.modules.logs = { init, loadLogs, populateServices, syncPolling, openFor };
})();
