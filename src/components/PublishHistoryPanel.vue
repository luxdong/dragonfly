<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import { useAppStore } from '../stores/app'
import { useConnStore } from '../stores/connections'
import type { PublishGroup, PublishRecord } from '../types'
import PublishHistoryItem from './PublishHistoryItem.vue'
import Dialog from './ui/Dialog.vue'
import JsonTextarea from './JsonTextarea.vue'
import DynamicValueMenu from './DynamicValueMenu.vue'

const { t } = useI18n()
const appStore = useAppStore()
const connStore = useConnStore()

const COLLAPSE_KEY = 'dragonfly.phCollapsed'
const collapsed = ref(localStorage.getItem(COLLAPSE_KEY) === '1')
const search = ref('')
/** 收起的 topic 分组 / 收藏分组（topic 用原字符串，分组用 grp:<id>） */
const folded = ref(new Set<string>())

watch(
  () => connStore.activeId,
  () => {
    folded.value = new Set()
    search.value = ''
    editingKey.value = ''
    draggingId.value = 0
    dropTargetId.value = null
  },
)

function toggleCollapsed() {
  collapsed.value = !collapsed.value
  localStorage.setItem(COLLAPSE_KEY, collapsed.value ? '1' : '0')
}

const list = computed(() => (connStore.activeId ? connStore.publishHistory[connStore.activeId] ?? [] : []))
const groups = computed(() => (connStore.activeId ? connStore.publishGroups[connStore.activeId] ?? [] : []))

const filtered = computed(() => {
  const q = search.value.trim().toLowerCase()
  const all = list.value
  if (!q) return all
  return all.filter(
    (r) =>
      r.topic.toLowerCase().includes(q) ||
      r.payload.toLowerCase().includes(q) ||
      (!!r.alias && r.alias.toLowerCase().includes(q)),
  )
})

/** 收藏段（未分组收藏）+ 收藏分组段 + 按 topic 分组的历史段（组内时间倒序，组按最新消息时间排序）。
 * group_id 指向已删除的分组时按未分组收藏处理 */
const sections = computed(() => {
  const groupIds = new Set(groups.value.map((g) => g.id))
  const pinnedItems = filtered.value.filter((r) => r.pinned && !groupIds.has(r.groupId))
  const groupSections = groups.value.map((g) => ({
    group: g,
    items: filtered.value.filter((r) => r.pinned && r.groupId === g.id),
  }))
  const byTopic = new Map<string, PublishRecord[]>()
  for (const r of filtered.value) {
    if (r.pinned) continue
    const arr = byTopic.get(r.topic)
    if (arr) arr.push(r)
    else byTopic.set(r.topic, [r])
  }
  const topics = [...byTopic.entries()]
    .map(([topic, items]) => ({ topic, items }))
    .sort((a, b) => (b.items[0]?.ts ?? 0) - (a.items[0]?.ts ?? 0))
  return { pinnedItems, groupSections, topics, total: filtered.value.length }
})

/** 有记录或已建分组就展示内容区（空分组是拖拽落点，不能随列表清空而消失） */
const hasContent = computed(() => list.value.length > 0 || groups.value.length > 0)

function toggleTopic(key: string) {
  const next = new Set(folded.value)
  if (next.has(key)) next.delete(key)
  else next.add(key)
  folded.value = next
}

function isFolded(key: string): boolean {
  return folded.value.has(key)
}

function apply(r: PublishRecord) {
  connStore.applyDraft(r)
}

async function togglePinned(r: PublishRecord) {
  const id = connStore.activeId
  if (!id) return
  try {
    await connStore.togglePublishPinned(id, r)
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

async function clearAll() {
  const id = connStore.activeId
  if (!id) return
  if (!confirm(t('pub.clearHistoryConfirm'))) return
  try {
    await connStore.clearPublishHistory(id)
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

// ---- 行内编辑（与 SubscriptionsPanel 同构）：记录别名编辑在 PublishHistoryItem 内，分组名编辑在本组件 ----
/** 正在编辑的对象：r:<记录 id> = 别名，grp:<分组 id> = 分组名；空串 = 无 */
const editingKey = ref('')
const editValue = ref('')
// v-for 作用域内不能用普通模板 ref（Vue 会收集成数组），用函数 ref 拿当前输入框
let groupEditInput: HTMLInputElement | null = null
function setGroupEditInput(el: unknown) {
  groupEditInput = (el as HTMLInputElement | null) ?? null
}

function startEdit(r: PublishRecord) {
  editingKey.value = 'r:' + r.id
}

async function saveEdit(r: PublishRecord, value: string) {
  if (editingKey.value !== 'r:' + r.id) return
  editingKey.value = ''
  const v = value.trim()
  if (v === r.alias) return
  try {
    await connStore.renamePublishHistory(r, v)
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

async function startGroupEdit(g: PublishGroup) {
  editingKey.value = 'grp:' + g.id
  editValue.value = g.name
  await nextTick()
  groupEditInput?.focus()
  groupEditInput?.select()
}

async function saveGroupEdit(g: PublishGroup) {
  if (editingKey.value !== 'grp:' + g.id) return
  editingKey.value = ''
  const v = editValue.value.trim()
  if (!v || v === g.name) return
  try {
    await connStore.renamePublishGroup(g, v)
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

function cancelEdit() {
  editingKey.value = ''
}

/** 新建分组并以默认名进入改名编辑，顺势完成命名 */
async function createGroup() {
  const id = connStore.activeId
  if (!id) return
  const g = await connStore.createPublishGroup(id, t('ph.newGroup'))
  if (g) await startGroupEdit(g)
}

async function deleteGroup(g: PublishGroup) {
  const id = connStore.activeId
  if (!id) return
  if (!confirm(t('ph.groupDeleteConfirm', { name: g.name }))) return
  try {
    await connStore.deletePublishGroup(id, g)
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}

/** 整组复制：新建「原名 副本」分组，组内收藏各复制一份（新组追加在分组列表末尾） */
async function copyGroup(g: PublishGroup) {
  const id = connStore.activeId
  if (!id) return
  await connStore.copyPublishGroup(id, g, `${g.name} ${t('ph.copySuffix')}`)
}

// ---- 拖拽归组（HTML5 DnD）：任意记录拖到分组头 = 收藏 + 归组，拖到「收藏」标题 = 仅收藏 ----
const draggingId = ref(0)
/** 悬停中的落点：0 = 收藏段，>0 = 分组 id，null = 无 */
const dropTargetId = ref<number | null>(null)

function onDragStart(r: PublishRecord, e: DragEvent) {
  draggingId.value = r.id
  e.dataTransfer?.setData('text/plain', String(r.id))
  if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move'
}

function onDragEnd() {
  draggingId.value = 0
  dropTargetId.value = null
}

function onDragOver(groupId: number) {
  if (!draggingId.value) return
  dropTargetId.value = groupId
}

function onDragLeave(groupId: number) {
  if (dropTargetId.value === groupId) dropTargetId.value = null
}

async function onDrop(e: DragEvent, groupId: number) {
  dropTargetId.value = null
  const id = Number(e.dataTransfer?.getData('text/plain')) || draggingId.value
  draggingId.value = 0
  const rec = list.value.find((x) => x.id === id)
  const cid = connStore.activeId
  if (!rec || !cid) return
  if (rec.pinned && rec.groupId === groupId) return // 已在该落点
  try {
    await connStore.movePublishHistoryToGroup(rec, groupId > 0 ? groupId : null)
  } catch (err) {
    appStore.toast(String(err), 'error')
  }
}

// ---- 编辑收藏内容（topic/payload）：弹窗修订，保存后原地更新记录（QoS/Retain 沿用原值） ----
const editVisible = ref(false)
const editRec = ref<PublishRecord | null>(null)
const editTopic = ref('')
const editPayload = ref('')
const peTa = ref<InstanceType<typeof JsonTextarea> | null>(null)
const peInsertBtn = ref<HTMLButtonElement | null>(null)
const peDvMenu = ref<InstanceType<typeof DynamicValueMenu> | null>(null)

function startContentEdit(r: PublishRecord) {
  editRec.value = r
  editTopic.value = r.topic
  editPayload.value = r.payload
  editVisible.value = true
}

async function saveContentEdit() {
  const rec = editRec.value
  if (!rec) return
  const topic = editTopic.value.trim()
  if (!topic) {
    appStore.toast('topic is required', 'error')
    return
  }
  // 与 publish 入口同一约束：MQTT 规范禁止 PUBLISH 携带通配符（MQTT-3.3.2-2）
  if (topic.includes('+') || topic.includes('#')) {
    appStore.toast("publish topic must not contain wildcard characters ('+' or '#')", 'error')
    return
  }
  try {
    await connStore.editPublishHistory(rec, topic, editPayload.value)
    editVisible.value = false
  } catch (e) {
    appStore.toast(String(e), 'error')
  }
}
</script>

<template>
  <div class="ph card">
    <div class="ph-head" :title="t('ph.collapse')" @click="toggleCollapsed">
      <span class="arrow">{{ collapsed ? '▸' : '▾' }}</span>
      <span class="ph-title">{{ t('ph.title') }}</span>
      <span class="badge">{{ list.length }}</span>
      <span v-if="!collapsed" class="head-actions">
        <button class="btn btn-ghost btn-sm" :title="t('ph.newGroup')" @click.stop="createGroup">＋</button>
        <button class="btn btn-ghost btn-sm del" :title="t('pub.clearHistory')" @click.stop="clearAll">🗑</button>
      </span>
    </div>

    <div v-if="!collapsed" class="ph-body" @click.stop>
      <input v-model="search" class="field-input ph-search" :placeholder="t('ph.search')" />

      <div class="ph-scroll">
        <template v-if="hasContent">
          <!-- 收藏（未分组收藏 + 拖拽落点：拖到标题 = 仅收藏不分组） -->
          <div class="ph-section">
            <div
              class="ph-section-title drop-head"
              :class="{ 'drop-target': dropTargetId === 0 }"
              @dragover.prevent="onDragOver(0)"
              @dragleave="onDragLeave(0)"
              @drop.prevent="onDrop($event, 0)"
            >⭐ {{ t('ph.pinned') }}</div>
            <PublishHistoryItem
              v-for="r in sections.pinnedItems"
              :key="'p' + r.id"
              :rec="r"
              :editing="editingKey === 'r:' + r.id"
              variant="fav"
              @apply="apply(r)"
              @edit="startEdit(r)"
              @edit-content="startContentEdit(r)"
              @save="(v) => saveEdit(r, v)"
              @cancel="cancelEdit"
              @toggle-pinned="togglePinned(r)"
              @dragstart="onDragStart(r, $event)"
              @dragend="onDragEnd"
            />
          </div>

          <!-- 收藏分组（可折叠 / 改名 / 删除；组头是拖拽落点） -->
          <div v-for="gs in sections.groupSections" :key="gs.group.id" class="ph-section">
            <div
              class="ph-group-head"
              :class="{ 'drop-target': dropTargetId === gs.group.id }"
              @click="toggleTopic('grp:' + gs.group.id)"
              @dragover.prevent="onDragOver(gs.group.id)"
              @dragleave="onDragLeave(gs.group.id)"
              @drop.prevent="onDrop($event, gs.group.id)"
            >
              <span class="arrow-sm">{{ isFolded('grp:' + gs.group.id) ? '▸' : '▾' }}</span>
              <input
                v-if="editingKey === 'grp:' + gs.group.id"
                :ref="setGroupEditInput"
                v-model="editValue"
                class="field-input ph-edit"
                :placeholder="t('ph.groupNamePlaceholder')"
                maxlength="50"
                @click.stop
                @keydown.enter.prevent="saveGroupEdit(gs.group)"
                @keydown.esc.prevent="cancelEdit"
                @blur="saveGroupEdit(gs.group)"
              />
              <template v-else>
                <span class="g-name" :title="gs.group.name">{{ gs.group.name }}</span>
                <span class="badge">{{ gs.items.length }}</span>
                <button class="star edit" :title="t('ph.groupCopy')" @click.stop="copyGroup(gs.group)">📋</button>
                <button class="star edit" :title="t('ph.groupRename')" @click.stop="startGroupEdit(gs.group)">✎</button>
                <button class="star edit" :title="t('ph.groupDelete')" @click.stop="deleteGroup(gs.group)">✕</button>
              </template>
            </div>
            <div v-if="!isFolded('grp:' + gs.group.id)">
              <div v-if="!gs.items.length" class="ph-drop-hint">{{ t('ph.emptyGroupHint') }}</div>
              <PublishHistoryItem
                v-for="r in gs.items"
                :key="'g' + r.id"
                :rec="r"
                :editing="editingKey === 'r:' + r.id"
                variant="fav"
                @apply="apply(r)"
                @edit="startEdit(r)"
                @edit-content="startContentEdit(r)"
                @save="(v) => saveEdit(r, v)"
                @cancel="cancelEdit"
                @toggle-pinned="togglePinned(r)"
                @dragstart="onDragStart(r, $event)"
                @dragend="onDragEnd"
              />
            </div>
          </div>

          <!-- 按 topic 分组 -->
          <div v-for="g in sections.topics" :key="g.topic" class="ph-section">
            <div class="ph-group-head" @click="toggleTopic(g.topic)">
              <span class="arrow-sm">{{ isFolded(g.topic) ? '▸' : '▾' }}</span>
              <span class="g-topic" :title="g.topic">{{ g.topic }}</span>
              <span class="badge">{{ g.items.length }}</span>
            </div>
            <div v-if="!isFolded(g.topic)">
              <PublishHistoryItem
                v-for="r in g.items"
                :key="r.id"
                :rec="r"
                :editing="editingKey === 'r:' + r.id"
                variant="topic"
                @apply="apply(r)"
                @edit="startEdit(r)"
                @save="(v) => saveEdit(r, v)"
                @cancel="cancelEdit"
                @toggle-pinned="togglePinned(r)"
                @dragstart="onDragStart(r, $event)"
                @dragend="onDragEnd"
              />
            </div>
          </div>

          <div v-if="sections.total === 0" class="ph-empty">{{ t('ph.empty') }}</div>
        </template>
        <div v-else class="ph-empty">{{ t('ph.empty') }}</div>
      </div>
    </div>

    <!-- 编辑收藏内容：topic/payload 手工修订（QoS/Retain 沿用原值，不在此处修改） -->
    <Dialog v-model="editVisible" :title="t('ph.editContent')" :width="640">
      <div class="pe-body">
        <div class="pe-meta">
          <span class="badge">Q{{ editRec?.qos }}</span>
          <span v-if="editRec?.retain" class="badge">R</span>
          <span class="pe-hint">{{ t('ph.editHint') }}</span>
        </div>
        <input v-model="editTopic" class="field-input pe-topic" :placeholder="t('pub.topicPlaceholder')" />
        <JsonTextarea ref="peTa" v-model="editPayload" class="pe-payload" :placeholder="t('pub.payloadPlaceholder')" />
        <DynamicValueMenu ref="peDvMenu" @insert="(s: string) => peTa?.insertAtCursor(s)" />
      </div>
      <template #footer>
        <button ref="peInsertBtn" class="btn btn-sm" :title="t('pub.insert')" @click="peDvMenu?.toggle(peInsertBtn)">
          {{ t('pub.insert') }} ▾
        </button>
        <span class="pe-foot-spacer" />
        <button class="btn" @click="editVisible = false">{{ t('common.cancel') }}</button>
        <button class="btn btn-primary" :disabled="!editRec" @click="saveContentEdit">{{ t('common.save') }}</button>
      </template>
    </Dialog>
  </div>
</template>

<style scoped>
.ph {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  margin: 0;
  position: relative;
}
.ph-head {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 10px 12px 8px;
  cursor: pointer;
  user-select: none;
}
.arrow {
  font-size: 11px;
  color: var(--text-faint);
}
.ph-title {
  font-weight: 600;
  font-size: 12px;
}
.head-actions {
  margin-left: auto;
  display: flex;
  gap: 2px;
}
.del {
  color: var(--danger);
  width: 28px;
  height: 28px;
  padding: 0;
  font-size: 15px;
  flex-shrink: 0;
}
.ph-body {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  padding: 0 8px 8px;
}
.ph-search {
  font-size: 12px;
  margin-bottom: 6px;
  flex-shrink: 0;
}
/* 面板唯一滚动容器：搜索框固定，列表整体滚动 */
.ph-scroll {
  flex: 1 1 0;
  min-height: 0;
  overflow-y: auto;
}
.ph-section {
  margin-bottom: 4px;
}
.ph-section-title {
  font-size: 11px;
  font-weight: 600;
  color: var(--primary);
  padding: 6px 4px 4px;
}
.ph-group-head {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 4px 4px;
  cursor: pointer;
  border-radius: var(--radius-sm);
  transition: background 0.12s;
}
.ph-group-head:hover {
  background: var(--panel-2);
}
.arrow-sm {
  font-size: 10px;
  color: var(--text-faint);
}
.g-topic {
  flex: 1;
  min-width: 0;
  font-family: var(--mono);
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.g-name {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  font-weight: 700;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.ph-edit {
  flex: 1;
  min-width: 0;
  font-size: 11px;
  padding: 2px 6px;
}
/* 分组改名输入框与展示态同字号（方案 A：组名 13px，见 design/ph-group-ui-preview.html） */
.ph-group-head .ph-edit {
  font-size: 13px;
}
/* 分组头的 ✎/✕ 与记录行一致：悬停显现 */
.ph-group-head .star.edit {
  opacity: 0;
}
.ph-group-head:hover .star.edit {
  opacity: 1;
}
.star {
  border: none;
  background: transparent;
  cursor: pointer;
  color: var(--text-faint);
  font-size: 13px;
  padding: 0 2px;
  line-height: 1;
}
.star:hover {
  color: var(--warning);
}
/* 拖拽悬停落点高亮 */
.drop-target {
  background: color-mix(in srgb, var(--primary) 16%, var(--panel-2));
  outline: 1px dashed var(--primary);
}
.ph-drop-hint {
  font-size: 11px;
  color: var(--text-faint);
  padding: 6px 8px 6px 16px;
  border: 1px dashed var(--border);
  border-radius: var(--radius-sm);
  margin: 2px 0 2px 14px;
}
.ph-empty {
  text-align: center;
  color: var(--text-faint);
  font-size: 12px;
  padding: 20px 0;
}
/* 编辑收藏内容弹窗 */
.pe-meta {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-bottom: 8px;
}
.pe-hint {
  font-size: 11px;
  color: var(--text-faint);
}
.pe-topic {
  margin-bottom: 10px;
  font-family: var(--mono);
}
.pe-payload {
  height: min(40vh, 320px);
}
.pe-foot-spacer {
  flex: 1;
}
.badge.retain {
  color: var(--warning);
}
</style>
