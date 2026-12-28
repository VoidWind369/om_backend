// ============================================================================
// ui.js · DOM 工具、状态映射、轻提示、弹层
// ============================================================================

export const $ = (selector, root = document) => root.querySelector(selector);
export const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const ESC_MAP = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** 所有插入 innerHTML 的动态内容都必须过这个函数 */
export function esc(value) {
  return String(value ?? '').replace(/[&<>"']/g, (char) => ESC_MAP[char]);
}

export function fmtInt(value) {
  const num = Number(value);
  if (!Number.isFinite(num)) return '—';
  return num.toLocaleString('zh-CN');
}

export function signed(value) {
  const num = Number(value) || 0;
  if (num > 0) return `+${num}`;
  return String(num);
}

const pad = (n) => String(n).padStart(2, '0');

/** 后端所有时间都是东八区无时区字符串，这里显式按 +08:00 解析，避免跨时区漂移 */
export function parseCnTime(text) {
  if (!text) return null;
  const matched = /^(\d{4})\/(\d{2})\/(\d{2})[ T](\d{2}):(\d{2}):(\d{2})$/.exec(String(text).trim());
  if (!matched) return null;
  const [, y, mo, d, h, mi, s] = matched;
  return Date.UTC(+y, +mo - 1, +d, +h - 8, +mi, +s);
}

export function fmtDateTime(text) {
  const ms = typeof text === 'number' ? text : parseCnTime(text);
  if (!ms) return esc(text || '—');
  const date = new Date(ms + 8 * 3600 * 1000);
  return `${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())} ${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}`;
}

export function fmtFullDateTime(text) {
  const ms = typeof text === 'number' ? text : parseCnTime(text);
  if (!ms) return esc(text || '—');
  const date = new Date(ms + 8 * 3600 * 1000);
  return `${date.getUTCFullYear()}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())} ${pad(
    date.getUTCHours(),
  )}:${pad(date.getUTCMinutes())}:${pad(date.getUTCSeconds())}`;
}

/** 剩余时长拆成"天/时/分/秒"，供作战钟与大倒计时复用 */
export function splitDuration(ms) {
  const total = Math.floor(Math.abs(ms) / 1000);
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const seconds = total % 60;
  return {
    days,
    hours,
    minutes,
    seconds,
    clock: days > 0 ? `${days}天 ${pad(hours)}:${pad(minutes)}:${pad(seconds)}` : `${pad(hours)}:${pad(minutes)}:${pad(seconds)}`,
    short: days > 0 ? `${days}天${hours}时` : hours > 0 ? `${hours}时${minutes}分` : `${minutes}分${seconds}秒`,
  };
}

// ---------------------------------------------------------------- 状态映射
// 后端返回的是中文标签，前端只做「标签 → 语义色」的映射，不重新定义业务含义。
const RESULT_TONE = { 赢: 'win', 输: 'lose', 默认: 'idle', 寄生虫: 'worm' };
const RECORD_STATE_TONE = {
  本盟匹配: 'idle',
  对手冻结: 'freeze',
  寄生虫: 'worm',
  匹配失败: 'lose',
  合作联盟: 'partner',
};
const CLAN_STATE_TONE = { 正常: 'win', 冻结: 'freeze', 寄生虫: 'worm', 未加盟: 'idle' };

export const toneOfResult = (label) => RESULT_TONE[label] || 'idle';
export const toneOfRecordState = (label) => RECORD_STATE_TONE[label] || 'idle';
export const toneOfClanState = (label) => CLAN_STATE_TONE[label] || 'idle';

export function chip(text, tone = 'idle', withDot = true) {
  if (!text) return '<span class="muted">—</span>';
  return `<span class="chip chip--${tone}">${
    withDot ? '<span class="chip__dot" aria-hidden="true"></span>' : ''
  }${esc(text)}</span>`;
}

export const resultChip = (label) => chip(label, toneOfResult(label));
export const resultWithReverse = (label, reverseCount) =>
  `${resultChip(label)}${
    reverseCount > 0 ? ` <span class="chip chip--accent">逆转 ${reverseCount} 次</span>` : ''
  }`;
export const stateChip = (label) => chip(label, toneOfRecordState(label));
export const clanStateChip = (label) => chip(label, toneOfClanState(label));

/** 判决类型：把「登记状态 + 结果」压成一个语义，供判决条取色与取名 */
export function verdictOf(record) {
  const state = record?.state || '';
  const result = record?.result || '';
  if (state === '合作联盟') return { kind: 'partner', glyph: '合作', name: '合作联盟对局' };
  if (state === '对手冻结') return { kind: 'freeze', glyph: '冻结', name: '对手冻结，不计分' };
  if (state === '寄生虫') return { kind: 'worm', glyph: '寄生', name: '对手为寄生虫账户' };
  if (state === '匹配失败') return { kind: 'fail', glyph: '失败', name: '匹配失败' };
  if (result === '赢') return { kind: 'win', glyph: '赢', name: '本盟匹配 · 胜' };
  if (result === '输') return { kind: 'lose', glyph: '输', name: '本盟匹配 · 负' };
  return { kind: 'fail', glyph: '待定', name: '结果未定' };
}

/** 结果对应的积分增量：赢 +1、输 -1，其余 0 */
export function resultDelta(result) {
  if (result === '赢') return 1;
  if (result === '输') return -1;
  return 0;
}

// ---------------------------------------------------------------- 轻提示
let toastId = 0;

export function toast(message, tone = 'info', timeout = 4200) {
  const host = $('#toasts');
  if (!host) return;
  const id = `toast-${++toastId}`;
  const node = document.createElement('div');
  node.className = `toast toast--${tone}`;
  node.id = id;
  node.innerHTML = `<span class="toast__msg">${esc(message)}</span>
    <button class="toast__close" type="button" aria-label="关闭提示">×</button>`;
  host.appendChild(node);

  const remove = () => {
    node.style.transition = 'opacity 160ms ease-out';
    node.style.opacity = '0';
    setTimeout(() => node.remove(), 180);
  };
  node.querySelector('.toast__close').addEventListener('click', remove);
  if (timeout > 0) setTimeout(remove, timeout);
}

// ---------------------------------------------------------------- 弹层
const layer = () => $('#layer');

let activeClose = null;

function clearLayer() {
  if (activeClose) {
    activeClose();
    activeClose = null;
  }
  const host = layer();
  if (host) host.innerHTML = '';
}

/** 关闭当前弹层（供 Esc / 遮罩点击调用） */
export function closeLayer() {
  clearLayer();
}

function mountLayer(html, { onMount, onClose } = {}) {
  clearLayer();
  const host = layer();
  host.innerHTML = html;

  const scrim = host.querySelector('.scrim');
  const panel = host.querySelector('.drawer, .modal');
  const previousFocus = document.activeElement;

  requestAnimationFrame(() => {
    scrim?.classList.add('is-open');
    panel?.classList.add('is-open');
  });

  let closed = false;
  function close() {
    if (closed) return;
    closed = true;
    scrim?.classList.remove('is-open');
    panel?.classList.remove('is-open');
    document.removeEventListener('keydown', onKey);
    setTimeout(() => {
      host.innerHTML = '';
      if (previousFocus instanceof HTMLElement) previousFocus.focus();
    }, 240);
    activeClose = null;
    if (onClose) onClose();
  }

  const onKey = (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      close();
    }
  };
  document.addEventListener('keydown', onKey);
  scrim?.addEventListener('click', close);
  host.querySelectorAll('[data-close]').forEach((node) => node.addEventListener('click', close));

  activeClose = close;

  const focusTarget = panel?.querySelector('input, select, textarea, button');
  setTimeout(() => focusTarget?.focus(), 60);

  if (onMount) onMount(panel, close);
  return { close };
}

/** 右侧详情抽屉 */
export function drawer({ title, subtitle = '', body, foot = '', onMount }) {
  const html = `
    <div class="scrim"></div>
    <aside class="drawer" role="dialog" aria-modal="true" aria-label="${esc(title)}">
      <header class="drawer__head">
        <div>
          <h2 class="panel__title">${esc(title)}</h2>
          ${subtitle ? `<p class="page-sub" style="margin-top:4px">${esc(subtitle)}</p>` : ''}
        </div>
        <button class="btn btn--ghost btn--sm" type="button" data-close>关闭</button>
      </header>
      <div class="drawer__body">${body}</div>
      ${foot ? `<footer class="drawer__foot">${foot}</footer>` : ''}
    </aside>`;
  return mountLayer(html, { onMount });
}

/** 确认对话：危险操作必须先过这一层 */
export function confirmDialog({ title, text, confirmText = '确认执行', cancelText = '取消', danger = false }) {
  return new Promise((resolve) => {
    const html = `
      <div class="scrim"></div>
      <div class="modal" role="alertdialog" aria-modal="true" aria-labelledby="modalTitle">
        <div class="modal__body">
          <h2 class="modal__title" id="modalTitle">${esc(title)}</h2>
          <p class="modal__text">${text}</p>
        </div>
        <div class="modal__foot">
          <button class="btn" type="button" data-cancel>${esc(cancelText)}</button>
          <button class="btn ${danger ? 'btn--danger' : 'btn--primary'}" type="button" data-confirm>
            ${esc(confirmText)}
          </button>
        </div>
      </div>`;

    let settled = false;
    const settle = (value) => {
      if (settled) return;
      settled = true;
      resolve(value);
    };

    mountLayer(html, {
      onClose: () => settle(false),
      onMount: (panel, close) => {
        panel.querySelector('[data-confirm]')?.addEventListener('click', () => {
          settle(true);
          close();
        });
        panel.querySelector('[data-cancel]')?.addEventListener('click', () => close());
      },
    });
  });
}

// ---------------------------------------------------------------- 占位块
export function emptyState(title, hint, actionHtml = '') {
  return `<div class="empty">
    <p class="empty__title">${esc(title)}</p>
    <p class="empty__hint">${esc(hint)}</p>
    ${actionHtml}
  </div>`;
}

export function skeletonTable(rows = 6, cols = 5) {
  const head = Array.from({ length: cols }, () => '<th><span class="skeleton" style="display:block;height:10px;width:70%"></span></th>').join('');
  const body = Array.from(
    { length: rows },
    () =>
      `<tr>${Array.from(
        { length: cols },
        () => '<td><span class="skeleton" style="display:block;height:12px;width:82%"></span></td>',
      ).join('')}</tr>`,
  ).join('');
  return `<div class="table-wrap"><table class="table"><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table></div>`;
}

export function errorBlock(error, retryAttr = 'data-retry') {
  return `<div class="empty">
    <p class="empty__title">没能取到数据</p>
    <p class="empty__hint">${esc(error?.message || '未知错误')}</p>
    <button class="btn btn--sm" type="button" ${retryAttr}>重试</button>
  </div>`;
}
