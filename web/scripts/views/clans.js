// ============================================================================
// views/clans.js · 部落档案
// 全量正常部落 + 任意标签精确查询；详情走右侧抽屉，维护动作按权限出现。
// ============================================================================

import { api, http } from '../api.js';
import {
  $,
  $$,
  chip,
  clanStateChip,
  confirmDialog,
  drawer,
  emptyState,
  esc,
  fmtInt,
  skeletonTable,
  toast,
} from '../ui.js';
import { can, invalidateClans, loadAllClans, PERM, session } from '../session.js';

const ALLIANCES = [
  { value: 0, label: '积分O盟' },
  { value: 1, label: '橘盟互刷' },
  { value: 2, label: '积分N盟' },
  { value: 3, label: '积分晋盟' },
  { value: 4, label: '黑白不战' },
  { value: 5, label: '未加盟' },
  { value: 6, label: '积分G盟' },
  { value: 7, label: '互刷Z盟' },
];

const CLAN_STATES = [
  { value: 0, label: '正常' },
  { value: 1, label: '冻结' },
  { value: 2, label: '寄生虫' },
  { value: 3, label: '未加盟' },
];

export async function clansView(view, params, ctx) {
  view.innerHTML = `
    <div class="page-head rise rise-1">
      <div>
        <h1 class="page-title">部落档案</h1>
        <p class="page-sub">正常状态部落按积分升序 · 点开看联络员与维护动作</p>
      </div>
      <div class="page-actions">
        <a class="btn" href="#/records">对战记录</a>
      </div>
    </div>

    <section class="panel rise rise-2">
      <header class="panel__head">
        <h2 class="panel__title">在册部落</h2>
        <span class="toolbar__count" id="clanCount">—</span>
      </header>
      <div class="panel__body">
        <div class="clans__bar">
          <div class="field" style="flex:1;min-width:220px">
            <label class="field__label" for="clanSearch">搜索</label>
            <input class="input" id="clanSearch" type="search" placeholder="部落名或标签" autocomplete="off" />
          </div>
          <div class="field">
            <label class="field__label" for="clanAlliance">联盟</label>
            <select class="select" id="clanAlliance">
              <option value="">全部联盟</option>
              ${ALLIANCES.map((item) => `<option value="${item.label}">${item.label}</option>`).join('')}
            </select>
          </div>
          <div class="field">
            <label class="field__label" for="clanSort">排序</label>
            <select class="select" id="clanSort">
              <option value="score-asc">积分升序</option>
              <option value="score-desc">积分降序</option>
              <option value="name">名称</option>
              <option value="updated">最近更新</option>
            </select>
          </div>
          <button class="btn" type="button" id="clanExact">按标签精确查询</button>
        </div>
      </div>
      <div class="panel__body panel__body--flush" id="clanBody">${skeletonTable(8, 6)}</div>
    </section>`;

  let all = [];
  let keyword = '';
  let alliance = '';
  let sort = 'score-asc';

  const body = $('#clanBody');
  const countNode = $('#clanCount');

  const paint = () => {
    const lower = keyword.trim().toLowerCase();
    let rows = all.filter((clan) => {
      if (alliance && clan.union !== alliance) return false;
      if (!lower) return true;
      return String(clan.name || '').toLowerCase().includes(lower) || String(clan.tag).toLowerCase().includes(lower);
    });

    rows = rows.slice();
    if (sort === 'score-desc') rows.sort((a, b) => b.score - a.score);
    else if (sort === 'name') rows.sort((a, b) => String(a.name).localeCompare(String(b.name), 'zh-CN'));
    else if (sort === 'updated') rows.sort((a, b) => String(b.modify_time || '').localeCompare(String(a.modify_time || '')));
    else rows.sort((a, b) => a.score - b.score);

    if (countNode) countNode.textContent = `${rows.length} / ${all.length} 个`;

    if (!rows.length) {
      body.innerHTML = `<div class="panel__body">${emptyState(
        '没有匹配的部落',
        '换个关键词，或用上方的「按标签精确查询」直接定位。',
      )}</div>`;
      return;
    }

    const maxAbs = Math.max(...all.map((clan) => Math.abs(clan.score)), 1);

    body.innerHTML = `<div class="table-wrap">
      <table class="table table--clans table--rows-clickable">
        <thead>
          <tr>
            <th style="width:56px">#</th>
            <th>部落</th>
            <th>联盟</th>
            <th>状态</th>
            <th style="text-align:right">积分</th>
            <th style="text-align:right">合作分</th>
            <th>联络员</th>
          </tr>
        </thead>
        <tbody>
          ${rows
            .map((clan, index) => {
              const width = Math.min(100, Math.round((Math.abs(clan.score) / maxAbs) * 100));
              const tone = clan.score < 0 ? 'is-neg' : 'is-pos';
              return `<tr data-clan="${esc(clan.tag)}" tabindex="0">
                <td><span class="rank">${index + 1}</span></td>
                <td>
                  <div class="cell-strong">${esc(clan.name || '(未命名)')}</div>
                  <div class="cell-tag">${esc(clan.tag)}</div>
                </td>
                <td>${chip(clan.union, 'idle', false)}</td>
                <td>${clanStateChip(clan.state)}</td>
                <td class="cell-num">
                  ${fmtInt(clan.score)}
                  <span class="scorebar" aria-hidden="true"><i class="${tone}" style="width:${width}%"></i></span>
                </td>
                <td class="cell-num">${fmtInt(clan.partner_score)}</td>
                <td class="tag">${(clan.openid_set || []).length} 人</td>
              </tr>`;
            })
            .join('')}
        </tbody>
      </table>
    </div>`;

    $$('[data-clan]', body).forEach((row) => {
      const open = () => openClan(row.dataset.clan, all);
      row.addEventListener('click', open);
      row.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          open();
        }
      });
    });
  };

  try {
    all = await loadAllClans(true);
    if (!ctx.alive()) return;
    paint();
  } catch (error) {
    body.innerHTML = `<div class="panel__body">${emptyState('没能取到部落列表', error.message)}</div>`;
  }

  $('#clanSearch').addEventListener('input', (event) => {
    keyword = event.target.value;
    paint();
  });
  $('#clanAlliance').addEventListener('change', (event) => {
    alliance = event.target.value;
    paint();
  });
  $('#clanSort').addEventListener('change', (event) => {
    sort = event.target.value;
    paint();
  });
  $('#clanExact').addEventListener('click', () => {
    const tag = normalizeTag($('#clanSearch').value);
    if (!tag.startsWith('#') || tag.length < 4) {
      toast('输入完整标签，例如 #2Y0LUYQ8', 'err');
      return;
    }
    openClan(tag, all, () => loadAllClans(true).then(() => paint()));
  });
}

function normalizeTag(raw) {
  let value = String(raw || '')
    .toUpperCase()
    .replace(/[\s　]+/g, '')
    .replace(/[井＃]/g, '#')
    .replace(/O/g, '0');
  if (value && !value.startsWith('#')) value = `#${value}`;
  return value;
}

async function openClan(tag, all, onChanged) {
  const cached = all.find((item) => item.tag === tag);
  let clan = cached;

  if (!clan) {
    try {
      clan = await api('/user/', { query: { tag } });
    } catch (error) {
      toast(error.message, 'err');
      return;
    }
  }

  const refresh = async () => {
    invalidateClans();
    const fresh = (await loadAllClans(true)).find((item) => item.tag === tag);
    if (fresh) clan = fresh;
    if (onChanged) await onChanged();
    render();
  };

  const render = () => {
    const contacts = clan.openid_set || [];
    const canMaintain = can(PERM.CLAN);
    const canStatus = can(PERM.CLAN_STATE);
    const canTicket = can(PERM.WORM);

    drawer({
      title: clan.name || '(未命名)',
      subtitle: `${clan.tag} · ${clan.union}`,
      body: `
        <div class="spec">
          <div class="cell"><span class="cell__label">积分</span><span class="cell__value cell__value--num">${fmtInt(
            clan.score,
          )}</span></div>
          <div class="cell"><span class="cell__label">合作分</span><span class="cell__value cell__value--num">${fmtInt(
            clan.partner_score,
          )}</span></div>
          <div class="cell"><span class="cell__label">联盟</span><span class="cell__value">${chip(
            clan.union,
            'idle',
            false,
          )}</span></div>
          <div class="cell"><span class="cell__label">状态</span><span class="cell__value">${clanStateChip(
            clan.state,
          )}</span></div>
          <div class="cell"><span class="cell__label">创建</span><span class="cell__value cell__value--num">${esc(
            clan.create_time || '—',
          )}</span></div>
          <div class="cell"><span class="cell__label">最近更新</span><span class="cell__value cell__value--num">${esc(
            clan.modify_time || '—',
          )}</span></div>
        </div>

        <div class="stack" style="gap:12px">
          <div class="eyebrow">联络员 · ${contacts.length}</div>
          ${
            contacts.length
              ? `<div class="contacts">${contacts
                  .map(
                    (contact) => `<div class="contact">
                      <span class="contact__id">${esc(contact.id)}</span>
                      <span class="dim">${esc(contact.name || '未设置昵称')}</span>
                      <span class="contact__qq">${
                        (contact.qq_set || []).length
                          ? esc((contact.qq_set || []).map((item) => item.qq).join(' / '))
                          : '未绑定 QQ'
                      }</span>
                      ${
                        canMaintain
                          ? `<button class="btn btn--sm btn--danger" type="button" data-drop="${esc(
                              contact.id,
                            )}">移除</button>`
                          : ''
                      }
                    </div>`,
                  )
                  .join('')}</div>`
              : '<p class="hint">还没有联络员，登记功能对所有人关闭。</p>'
          }
          ${
            canMaintain
              ? `<div class="row" style="gap:8px">
                  <input class="input input--mono" id="newContact" placeholder="身份号（数字 ID）" inputmode="numeric" style="max-width:200px" />
                  <button class="btn btn--sm" type="button" id="addContact">添加联络员</button>
                </div>`
              : ''
          }
        </div>

        ${
          canMaintain || canStatus || canTicket
            ? `<div class="stack" style="gap:12px">
                <div class="eyebrow">维护动作</div>
                ${
                  canMaintain
                    ? `<div class="row wrap" style="gap:8px">
                        <input class="input" id="newName" placeholder="新名称" value="${esc(clan.name || '')}" style="max-width:200px" />
                        <button class="btn btn--sm" type="button" id="renameClan">改名</button>
                      </div>`
                    : ''
                }
                ${
                  canStatus
                    ? `<div class="row wrap" style="gap:8px">
                        <select class="select" id="newState" style="max-width:150px" aria-label="部落状态">
                          ${CLAN_STATES.map(
                            (item) =>
                              `<option value="${item.value}" ${
                                item.label === clan.state ? 'selected' : ''
                              }>${item.label}</option>`,
                          ).join('')}
                        </select>
                        <button class="btn btn--sm" type="button" id="changeState">改状态</button>
                      </div>`
                    : ''
                }
                ${
                  canMaintain
                    ? `<div class="row wrap" style="gap:8px">
                        <select class="select" id="newAlliance" style="max-width:170px" aria-label="转移联盟">
                          ${ALLIANCES.map(
                            (item) =>
                              `<option value="${item.value}" ${item.label === clan.union ? 'selected' : ''}>${
                                item.label
                              }</option>`,
                          ).join('')}
                        </select>
                        <button class="btn btn--sm btn--danger" type="button" id="changeAlliance">转移联盟</button>
                      </div>`
                    : ''
                }
                ${
                  canTicket
                    ? `<div class="row wrap" style="gap:8px">
                        <input class="input input--mono" id="ticketNum" type="number" min="1" max="100" value="1" style="max-width:100px" aria-label="逆转券张数" />
                        <button class="btn btn--sm" type="button" id="grantTicket">发放逆转券</button>
                      </div>`
                    : ''
                }
                ${can(PERM.SCORE) ? '<p class="hint">积分修正与逆转请到「记录」里按条操作。</p>' : ''}
              </div>`
            : ''
        }`,
      onMount: (panel) => wireDrawer(panel, clan, refresh),
    });
  };

  render();
}

function wireDrawer(panel, clan, refresh) {
  const guard = async (action, successText) => {
    try {
      await action();
      toast(successText, 'ok');
      await refresh();
    } catch (error) {
      toast(error.message, 'err');
    }
  };

  panel.querySelectorAll('[data-drop]').forEach((button) => {
    button.addEventListener('click', async () => {
      const id = button.dataset.drop;
      const ok = await confirmDialog({
        title: '移除联络员',
        text: `把身份 ${esc(id)} 从 ${esc(clan.tag)} 的联络员名单里移除，该身份将无法再登记此部落。`,
        confirmText: '确认移除',
        danger: true,
      });
      if (!ok) return;
      await guard(() => http.del('/user/add/openid/', { tag: clan.tag, openid: Number(id) }), '已移除联络员');
    });
  });

  panel.querySelector('#addContact')?.addEventListener('click', async () => {
    const raw = panel.querySelector('#newContact').value.trim();
    if (!/^\d+$/.test(raw)) {
      toast('身份号应为纯数字', 'err');
      return;
    }
    await guard(() => http.post('/user/add/openid/', { tag: clan.tag, id: Number(raw) }), '已添加联络员');
  });

  panel.querySelector('#renameClan')?.addEventListener('click', async () => {
    const name = panel.querySelector('#newName').value.trim();
    if (!name) {
      toast('名称不能为空', 'err');
      return;
    }
    await guard(() => http.post('/user/update/name/', { tag: clan.tag, name }), '已改名');
  });

  panel.querySelector('#changeState')?.addEventListener('click', async () => {
    const value = Number(panel.querySelector('#newState').value);
    const label = CLAN_STATES.find((item) => item.value === value)?.label || value;
    const ok = await confirmDialog({
      title: '修改部落状态',
      text: `把 ${esc(clan.tag)} 的状态改为「${esc(label)}」。寄生虫状态若近 3 个月有匹配记录，后端会拒绝。`,
      confirmText: '确认修改',
    });
    if (!ok) return;
    await guard(() => http.post('/user/update/state/', { tag: clan.tag, statechoices: value }), '状态已更新');
  });

  panel.querySelector('#changeAlliance')?.addEventListener('click', async () => {
    const value = Number(panel.querySelector('#newAlliance').value);
    const label = ALLIANCES.find((item) => item.value === value)?.label || value;
    const ok = await confirmDialog({
      title: '转移联盟',
      text: `把 ${esc(clan.tag)} 转移到「${esc(label)}」，并<b>重算全部历史积分基准</b>，部落积分归零重算。此动作影响历史记录，谨慎执行。`,
      confirmText: '确认转移',
      danger: true,
    });
    if (!ok) return;
    await guard(() => http.put('/union/change/', { tag: clan.tag, unionchoices: value }), '联盟已转移');
  });

  panel.querySelector('#grantTicket')?.addEventListener('click', async () => {
    const num = Number(panel.querySelector('#ticketNum').value);
    if (!Number.isInteger(num) || num <= 0 || num > 100) {
      toast('张数需在 1–100 之间', 'err');
      return;
    }
    await guard(() => http.post('/sure/win/', { my_tag: clan.tag, num }), `已发放 ${num} 张逆转券`);
  });
}
