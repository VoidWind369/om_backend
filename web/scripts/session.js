// ============================================================================
// session.js · 登录态与只读缓存
// ============================================================================

import { api } from './api.js';

/** 后台权限编号，与 permissions 表一致 */
export const PERM = {
  ADMIN: 1, // 添加管理员
  CLAN: 2, // 添加部落 / 改名 / 转移联盟 / 联络员
  WORM: 3, // 添加寄生虫 / 发放逆转券
  ROUND: 4, // 添加时间
  CLAN_STATE: 5, // 修改部落状态
  DELETE_RECORD: 6, // 删除部落记录
  SCORE: 7, // 修改积分 / 逆转输赢
  PUBLISH: 8, // 发布 40 时间
};

export const PERM_LABEL = {
  1: '添加管理员',
  2: '添加部落',
  3: '添加寄生虫',
  4: '添加时间',
  5: '修改部落状态',
  6: '删除部落记录',
  7: '修改积分',
  8: '发布 40 时间',
};

export const session = {
  account: null,
  powers: new Set(),
  /** /openid/ 返回的绑定部落（含非正常状态） */
  clans: [],
  round: null,
};

export function can(permission) {
  return session.powers.has(permission);
}

/**
 * 页面级的准入条件：不满足时导航项不渲染、直接输入 hash 也会被挡回指挥台。
 *
 * 注意这只是「少显示点了也白点的东西」——每个写接口后端仍会独立校验权限，
 * 前端隐藏永远不是安全边界。
 */
export const ROUTE_PERMS = {
  ops: [PERM.ADMIN, PERM.WORM, PERM.ROUND, PERM.SCORE, PERM.PUBLISH],
};

export function canOpenRoute(name) {
  const need = ROUTE_PERMS[name];
  if (!need) return true;
  return need.some((id) => session.powers.has(id));
}

/** 该身份能否进入运营后台 */
export function isOperator() {
  return canOpenRoute('ops');
}

/** 只有「正常」状态部落可以登记 */
export function myNormalClans() {
  return session.clans.filter((clan) => clan.state === '正常');
}

export async function loadSession() {
  const data = await api('/openid/');
  session.account = data;
  session.powers = new Set(data.admin_power || []);
  session.clans = data.user || [];
  return data;
}

/** /time/ 需要绑定正常部落或超管，失败时静默降级为「无轮次」 */
export async function loadRound() {
  try {
    session.round = await api('/time/');
  } catch {
    session.round = null;
  }
  return session.round;
}

let allClansCache = { at: 0, data: [] };

/** 全量正常部落（公开接口）。页面间共享 15 秒缓存，避免来回切换重复拉 482 条。 */
export async function loadAllClans(force = false) {
  if (!force && Date.now() - allClansCache.at < 15000) return allClansCache.data;
  const data = (await api('/user/all/')) || [];
  allClansCache = { at: Date.now(), data };
  return data;
}

export function invalidateClans() {
  allClansCache = { at: 0, data: [] };
}

/** 当前身份在某部落的权限判断交给后端，这里只做前端展示层的粗筛 */
export function hasAnyPower() {
  return session.powers.size > 0;
}
