<script setup lang="ts">
/**
 * JSON 着色 payload 输入框：透明文字 textarea 叠在着色 <pre> 之上。
 * - 滚动收敛在外层根容器（overflow-y: auto），pre 撑开自然高度、textarea 绝对定位铺满
 *   inner，两层宽度恒等，不存在逐层滚动同步与滚动条宽度错位问题；
 * - 常驻叠层：类 JSON 着色、其余文本纯转义 + `${...}` 动态值占位符着色，输入中途不会
 *   有视觉跳变；
 * - 文字透明、caret 与选区保持可见；::placeholder 显式恢复色；
 * - keydown（Ctrl+Enter）经 attrs 落在根元素，由 textarea 冒泡触发，与原 textarea 等效。
 */
import { computed, nextTick, ref } from 'vue'
import { jsonToHtml, looksLikeJson, textWithVarsHtml } from '../jsonHighlight'

defineProps<{
  placeholder?: string
  disabled?: boolean
}>()

const model = defineModel<string>({ default: '' })

const taEl = ref<HTMLTextAreaElement | null>(null)

const html = computed(() => (looksLikeJson(model.value) ? jsonToHtml(model.value) : textWithVarsHtml(model.value)))

/** 在光标处插入文本（选中内容被替换），插入后光标落在新文本之后 */
async function insertAtCursor(text: string) {
  const ta = taEl.value
  if (!ta) return
  const start = ta.selectionStart ?? model.value.length
  const end = ta.selectionEnd ?? start
  const next = model.value.slice(0, start) + text + model.value.slice(end)
  model.value = next
  await nextTick()
  ta.focus()
  ta.setSelectionRange(start + text.length, start + text.length)
}

defineExpose({
  focus: () => taEl.value?.focus(),
  insertAtCursor,
})
</script>

<template>
  <div class="json-ta" :class="{ disabled }">
    <div class="json-ta-inner">
      <pre class="json-ta-hl" aria-hidden="true" v-html="html" />
      <textarea
        ref="taEl"
        v-model="model"
        class="json-ta-input"
        :placeholder="placeholder"
        :disabled="disabled"
        spellcheck="false"
      />
    </div>
  </div>
</template>

<style scoped>
/* 视觉接管 .field-textarea（背景/边框/圆角/焦点环在根容器上，内部两层透明） */
.json-ta {
  position: relative;
  width: 100%;
  background: var(--panel-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-md);
  overflow-y: auto;
  transition:
    border-color 0.15s,
    box-shadow 0.15s,
    background 0.15s;
}
.json-ta:hover {
  border-color: color-mix(in srgb, var(--text-faint) 55%, var(--border));
}
.json-ta:focus-within {
  border-color: var(--primary);
  box-shadow: var(--focus-ring);
}
.json-ta.disabled {
  opacity: 0.55;
  cursor: not-allowed;
}
.json-ta-inner {
  position: relative;
  min-height: 100%;
}
/* 着色层：普通流撑开高度；与输入层必须逐项一致的字体/行高/padding/换行规则 */
.json-ta-hl {
  margin: 0;
  padding: 7px 10px;
  font-family: var(--mono);
  font-size: var(--fs-base);
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-all;
  overflow-wrap: anywhere;
  color: var(--text);
  pointer-events: none;
  user-select: none;
}
/* 输入层：文字透明、caret/选区可见；尺寸跟随着色层，自身永不滚动 */
.json-ta-input {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  margin: 0;
  padding: 7px 10px;
  border: none;
  outline: none;
  background: transparent;
  font-family: var(--mono);
  font-size: var(--fs-base);
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-all;
  overflow-wrap: anywhere;
  color: transparent;
  caret-color: var(--text);
  overflow: hidden;
  resize: none;
}
.json-ta-input::placeholder {
  color: var(--text-faint);
}
.json-ta-input::selection {
  /* 半透明：选区背景之下仍能看到着色层的文字 */
  background: color-mix(in srgb, var(--primary) 30%, transparent);
}
</style>
