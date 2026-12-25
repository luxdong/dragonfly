<script setup lang="ts">
import { nextTick, ref, watch } from 'vue'
import { useI18n } from '../i18n'
import type { PublishRecord } from '../types'

/**
 * 发布历史单条记录（收藏段 / 收藏分组段 / topic 段共用）。
 * 别名行内编辑的草稿由本组件持有：进入编辑态时从 rec 初始化，Enter/blur 保存、Esc 取消；
 * 编辑态禁用拖拽（避免输入框选中与 dragstart 冲突）。
 */
const props = defineProps<{
  rec: PublishRecord
  /** 进入别名编辑态（输入框替换主文案行） */
  editing: boolean
  /** fav = 收藏段/分组段（主文案 = 别名 || topic，无别名附 payload 预览）；topic = topic 段（主文案 = 别名 || payload 预览） */
  variant: 'fav' | 'topic'
}>()

const emit = defineEmits<{
  apply: []
  edit: []
  /** 编辑收藏内容（topic/payload），仅收藏记录触发 */
  editContent: []
  save: [value: string]
  cancel: []
  togglePinned: []
  dragstart: [e: DragEvent]
  dragend: []
}>()

const { t } = useI18n()

const draft = ref('')
const input = ref<HTMLInputElement | null>(null)

watch(
  () => props.editing,
  async (on) => {
    if (!on) return
    draft.value = props.rec.alias
    await nextTick()
    input.value?.focus()
    input.value?.select()
  },
)

function fmtTime(ts: number) {
  return new Date(ts).toLocaleTimeString('zh-CN', { hour12: false })
}
</script>

<template>
  <div
    class="ph-item"
    :class="{ pinned: rec.pinned }"
    :draggable="!editing"
    @click="emit('apply')"
    @dragstart="emit('dragstart', $event)"
    @dragend="emit('dragend')"
  >
    <div v-if="editing" class="pi-line">
      <input
        ref="input"
        v-model="draft"
        class="field-input ph-edit"
        :placeholder="t('ph.aliasPlaceholder')"
        maxlength="100"
        @click.stop
        @keydown.enter.prevent="emit('save', draft)"
        @keydown.esc.prevent="emit('cancel')"
        @blur="emit('save', draft)"
      />
      <span v-if="variant === 'fav'" class="badge">Q{{ rec.qos }}</span>
      <span v-if="variant === 'fav' && rec.retain" class="badge retain">R</span>
    </div>
    <!-- 单行布局（方案 A，见 design/ph-group-ui-preview.html）：主文案 → 时间紧跟 → 徽章与操作靠右 -->
    <div v-else class="pi-line">
      <template v-if="variant === 'fav'">
        <!-- 有别名：只显示别名（topic/payload 不再展示，点击仍回填完整内容） -->
        <span v-if="rec.alias" class="pi-alias" :title="rec.alias">{{ rec.alias }}</span>
        <span v-else class="pi-topic" :title="rec.topic">{{ rec.topic }}</span>
      </template>
      <!-- topic 段：topic 在组头，主文案 = 别名 || payload 预览 -->
      <span v-else-if="rec.alias" class="pi-alias" :title="rec.alias">{{ rec.alias }}</span>
      <span v-else class="pi-payload" :title="rec.payload">{{ rec.payload }}</span>
      <span class="pi-time">{{ fmtTime(rec.ts) }}</span>
      <span class="pi-spacer"></span>
      <template v-if="variant === 'fav'">
        <span class="badge">Q{{ rec.qos }}</span>
        <span v-if="rec.retain" class="badge retain">R</span>
      </template>
      <button v-if="rec.pinned" class="star edit" :title="t('ph.editContent')" @click.stop="emit('editContent')">📝</button>
      <button class="star edit" :title="t('ph.rename')" @click.stop="emit('edit')">✎</button>
      <button class="star" :class="{ on: rec.pinned }" title="★" @click.stop="emit('togglePinned')">★</button>
    </div>
    <div v-if="variant === 'fav' && !rec.alias && !editing" class="pi-payload sub">{{ rec.payload }}</div>
  </div>
</template>

<style scoped>
.ph-item {
  padding: 5px 8px;
  margin: 2px 0 2px 14px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  border: 1px solid var(--border);
  background: var(--panel);
  transition: background 0.12s;
}
.ph-item:hover {
  background: var(--panel-2);
}
.ph-item.pinned {
  border-color: color-mix(in srgb, var(--warning) 45%, var(--border));
}
.pi-line {
  display: flex;
  align-items: center;
  gap: 6px;
}
/* 单行布局：主文案可截断收缩，时间/徽章/操作固定不缩 */
.pi-topic {
  min-width: 0;
  font-family: var(--mono);
  font-size: 11px;
  font-weight: 600;
  color: var(--text-dim);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* 别名是唯一主文案（有别名时 topic/payload 均不展示）；品牌蓝与 UI 主色统一（方案 2，见 design/alias-preview.html） */
.pi-alias {
  min-width: 0;
  font-family: var(--mono);
  font-size: 12px;
  font-weight: 600;
  color: var(--primary);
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
/* 悬停显示 ✎ 编辑别名按钮 */
.star.edit {
  opacity: 0;
}
.ph-item:hover .star.edit {
  opacity: 1;
}
.pi-payload {
  min-width: 0;
  font-family: var(--mono);
  font-size: 11px;
  color: var(--text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
/* 无别名时主文案行下方的 payload 预览 */
.pi-payload.sub {
  margin-top: 2px;
}
.pi-time {
  font-size: 10.5px;
  color: var(--text-faint);
  font-family: var(--mono);
  white-space: nowrap;
  flex-shrink: 0;
}
.pi-spacer {
  flex: 1;
}
.pi-line .badge,
.pi-line .star {
  flex-shrink: 0;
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
.star.on {
  color: var(--warning);
}
.badge.retain {
  color: var(--warning);
}
</style>
