(() => {
  'use strict';

  // This file deliberately loads synchronously before the stylesheet: apply the
  // resolved theme before first paint without requiring inline script or CSP exceptions.
  const THEME_KEY = 'linkvirel.theme.v1';
  const root = document.documentElement;
  const systemTheme = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  let preference = null;
  try {
    const saved = localStorage.getItem(THEME_KEY);
    if (saved === 'light' || saved === 'dark') preference = saved;
  } catch (_) { /* Storage is optional, including in restricted browsers. */ }

  function applyTheme() {
    root.dataset.theme = preference || (systemTheme && systemTheme.matches ? 'dark' : 'light');
    root.dataset.themePreference = preference || 'system';
    for (const choice of ['light', 'dark', 'system']) {
      const button = document.getElementById(`theme-${choice}`);
      if (button) button.setAttribute('aria-pressed', String(choice === (preference || 'system')));
    }
  }

  function selectTheme(choice) {
    preference = choice === 'system' ? null : choice;
    try {
      if (preference) localStorage.setItem(THEME_KEY, preference);
      else localStorage.removeItem(THEME_KEY);
    } catch (_) { /* The selected theme still applies to this page. */ }
    applyTheme();
  }

  applyTheme();
  if (systemTheme) {
    if (typeof systemTheme.addEventListener === 'function') systemTheme.addEventListener('change', applyTheme);
    else if (typeof systemTheme.addListener === 'function') systemTheme.addListener(applyTheme);
  }
  window.addEventListener('storage', (event) => {
    if (event.key !== THEME_KEY && event.key !== null) return;
    preference = event.newValue === 'light' || event.newValue === 'dark' ? event.newValue : null;
    applyTheme();
  });

  function initializeWorkspace() {
    for (const choice of ['light', 'dark', 'system']) {
      document.getElementById(`theme-${choice}`).addEventListener('click', () => selectTheme(choice));
    }
    applyTheme();
    const HISTORY_KEY = 'linkvirel.short-links.v1';
    const MAX_HISTORY = 5;
    const form = document.querySelector('#shorten-form');
    const longInput = document.querySelector('#long-url');
    const maxLongUrlChars = Number(longInput.dataset.maxLongUrlChars);
    const shortInput = document.querySelector('#short-key');
    const tokenInput = document.querySelector('#api-token');
    const submitButton = document.querySelector('#submit-button');
    const submitLabel = submitButton.querySelector('.button-label');
    const errorBox = document.querySelector('#form-error');
    const resultSection = document.querySelector('#result-section');
    const resultLink = document.querySelector('#result-link');
    const copyResult = document.querySelector('#copy-result');
    const announcement = document.querySelector('#result-announcement');
    const historyList = document.querySelector('#history-list');
    const historyEmpty = document.querySelector('#history-empty');
    const clearHistory = document.querySelector('#clear-history');
    const toast = document.querySelector('#toast');
    let pending = false;
    let toastTimer;
    let history = readHistory();

    document.querySelector('#domain-prefix').textContent = `${window.location.host}/`;

    function httpUrl(value) {
      try {
        const url = new URL(value);
        return url.protocol === 'http:' || url.protocol === 'https:';
      } catch (_) {
        return false;
      }
    }

    function readHistory() {
      try {
        const entries = JSON.parse(localStorage.getItem(HISTORY_KEY) || '[]');
        if (!Array.isArray(entries)) return [];
        return entries.filter((entry) => entry && typeof entry.url === 'string' && httpUrl(entry.url) && typeof entry.createdAt === 'number' && Number.isFinite(entry.createdAt)).slice(0, MAX_HISTORY);
      } catch (_) {
        return [];
      }
    }

    function saveHistory() {
      try {
        if (history.length) localStorage.setItem(HISTORY_KEY, JSON.stringify(history));
        else localStorage.removeItem(HISTORY_KEY);
      } catch (_) {
        // Storage may be unavailable in private browsing; shortening still works.
      }
    }

    function svgIcon(kind) {
      const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
      svg.setAttribute('viewBox', '0 0 20 20');
      svg.setAttribute('fill', 'none');
      svg.setAttribute('aria-hidden', 'true');
      const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
      path.setAttribute('d', kind === 'copy' ? 'M7 7h9v10H7V7Zm5.5-3H5a1 1 0 0 0-1 1v7.5' : 'm8 12 4-4M6.5 9.5l-1.4 1.4a3 3 0 0 0 4.2 4.2l2.6-2.6m1.6-2 1.4-1.4a3 3 0 0 0-4.2-4.2L8.1 7.5');
      path.setAttribute('stroke', 'currentColor');
      path.setAttribute('stroke-width', '1.4');
      path.setAttribute('stroke-linecap', 'round');
      path.setAttribute('stroke-linejoin', 'round');
      svg.append(path);
      return svg;
    }

    function renderHistory() {
      historyList.replaceChildren();
      historyEmpty.hidden = history.length > 0;
      historyList.hidden = history.length === 0;
      clearHistory.hidden = history.length === 0;
      for (const entry of history) {
        const row = document.createElement('li');
        row.className = 'history-row';
        const link = document.createElement('a');
        link.className = 'history-link';
        link.href = entry.url;
        link.textContent = entry.url.replace(/^https?:\/\//, '');
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        const time = document.createElement('time');
        time.className = 'history-time';
        const date = new Date(entry.createdAt);
        if (!Number.isNaN(date.getTime())) {
          time.dateTime = date.toISOString();
          time.textContent = date.toLocaleString('zh-CN', { month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit', hour12: false });
        }
        const copy = document.createElement('button');
        copy.type = 'button';
        copy.className = 'history-copy';
        copy.setAttribute('aria-label', `复制短链接 ${entry.url}`);
        copy.title = '复制链接';
        copy.append(svgIcon('copy'));
        copy.addEventListener('click', () => copyText(entry.url));
        row.append(link, time, copy);
        historyList.append(row);
      }
    }

    function notify(message) {
      clearTimeout(toastTimer);
      toast.textContent = message;
      toast.hidden = false;
      toastTimer = setTimeout(() => { toast.hidden = true; }, 3000);
    }

    async function copyText(value) {
      try {
        if (navigator.clipboard && window.isSecureContext) {
          await navigator.clipboard.writeText(value);
        } else {
          const previousFocus = document.activeElement;
          const temporary = document.createElement('textarea');
          temporary.value = value;
          temporary.setAttribute('readonly', '');
          temporary.style.position = 'fixed';
          temporary.style.opacity = '0';
          document.body.append(temporary);
          temporary.select();
          const copied = document.execCommand('copy');
          temporary.remove();
          if (previousFocus && typeof previousFocus.focus === 'function') previousFocus.focus();
          if (!copied) throw new Error('copy unavailable');
        }
        notify('已复制');
      } catch (_) {
        notify('无法自动复制，请手动复制。');
      }
    }

    function showError(message, input) {
      errorBox.textContent = message;
      errorBox.hidden = false;
      if (input) {
        input.setAttribute('aria-invalid', 'true');
        input.focus();
      }
    }

    function clearError() {
      errorBox.hidden = true;
      errorBox.textContent = '';
      longInput.removeAttribute('aria-invalid');
      shortInput.removeAttribute('aria-invalid');
    }

    function busy(value) {
      pending = value;
      submitButton.disabled = value;
      submitButton.classList.toggle('is-loading', value);
      submitLabel.textContent = value ? '正在生成' : '生成短链接';
      form.setAttribute('aria-busy', String(value));
    }

    form.addEventListener('submit', async (event) => {
      event.preventDefault();
      if (pending) return;
      clearError();
      const longUrl = longInput.value.trim();
      const shortKey = shortInput.value.trim();
      if (!longUrl || !httpUrl(longUrl) || /[\r\n]/.test(longUrl)) {
        showError('请填写以 http:// 或 https:// 开头的完整链接。', longInput);
        return;
      }
      if (Number.isSafeInteger(maxLongUrlChars) && maxLongUrlChars > 0) {
        let remaining = maxLongUrlChars;
        // String iteration counts Unicode code points, unlike HTML maxlength.
        for (const _ of longUrl) {
          if (--remaining < 0) {
            showError(`原始链接过长，最多支持 ${maxLongUrlChars} 个字符。`, longInput);
            return;
          }
        }
      }
      if (shortKey && !/^[A-Za-z0-9_-]{1,20}$/.test(shortKey)) {
        showError('短码最多 20 位，仅支持字母、数字、短横线与下划线。', shortInput);
        return;
      }

      busy(true);
      resultSection.hidden = true;
      announcement.textContent = '';
      const controller = new AbortController();
      const timer = setTimeout(() => controller.abort(), 15000);
      try {
        const headers = { 'Content-Type': 'application/json', 'Accept': 'application/json' };
        const token = tokenInput.value.trim();
        if (token) headers.Authorization = `Bearer ${token}`;
        const response = await fetch('/short', { method: 'POST', headers, body: JSON.stringify({ longUrl, shortKey }), signal: controller.signal, cache: 'no-store', credentials: 'omit' });
        let data;
        try { data = await response.json(); } catch (_) { throw new Error(response.status >= 500 ? '服务暂时不可用，请稍后重试。' : '服务返回了无法识别的响应。'); }
        if (!response.ok || data.Code !== 1) {
          if (response.status === 401 || response.status === 403) throw new Error('访问凭证缺失或不正确，请展开「访问凭证」填写 API Key。');
          if (response.status === 429) throw new Error('当前请求较多，请稍等片刻再试。');
          if (typeof data.Message === 'string' && data.Message.startsWith('short key already exists')) throw new Error('短码已被使用，请换一个。');
          throw new Error(typeof data.Message === 'string' && data.Message ? data.Message : '短链接生成失败，请稍后重试。');
        }
        if (typeof data.ShortUrl !== 'string' || !httpUrl(data.ShortUrl)) throw new Error('服务未返回有效的短链接，请联系管理员。');
        resultLink.href = data.ShortUrl;
        resultLink.textContent = data.ShortUrl;
        resultSection.hidden = false;
        announcement.textContent = `已生成：${data.ShortUrl}`;
        history = [{ url: data.ShortUrl, createdAt: Date.now() }, ...history.filter((entry) => entry.url !== data.ShortUrl)].slice(0, MAX_HISTORY);
        saveHistory();
        renderHistory();
        copyResult.focus({ preventScroll: true });
        resultSection.scrollIntoView({ behavior: window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth', block: 'nearest' });
      } catch (error) {
        showError(error.name === 'AbortError' ? '请求超时，请检查网络后重试。' : error instanceof TypeError ? '无法连接到服务，请检查网络后重试。' : error.message || '生成失败，请稍后重试。');
      } finally {
        clearTimeout(timer);
        busy(false);
      }
    });

    longInput.addEventListener('input', clearError);
    shortInput.addEventListener('input', clearError);
    copyResult.addEventListener('click', () => { if (resultLink.href) copyText(resultLink.href); });
    clearHistory.addEventListener('click', () => {
      history = [];
      saveHistory();
      renderHistory();
      notify('已清空本机记录');
    });
    renderHistory();
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', initializeWorkspace, { once: true });
  else initializeWorkspace();
})();
