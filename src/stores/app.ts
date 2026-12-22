import { defineStore } from 'pinia'
import { api } from '../api'
import { useI18n } from '../i18n'
import type { AppSettings, ConnectionProfile, EnvVar, UpdateInfo } from '../types'

interface Toast {
  id: number
  msg: string
  type: 'info' | 'error' | 'success'
}

let toastSeq = 0

export const useAppStore = defineStore('app', {
  state: () => ({
    settings: {
      theme: 'light',
      lang: 'zh',
      maxMessagesInMemory: 1000,
      autoResub: true,
    } as AppSettings,
    inited: false,
    toasts: [] as Toast[],
    /** 连接表单（全屏模式：打开时左侧栏隐藏） */
    connForm: {
      visible: false,
      editing: null as ConnectionProfile | null,
    },
    /** 连接面板（侧栏）手动收起 */
    sidebarCollapsed: localStorage.getItem('dragonfly.sidebarCollapsed') === '1',
    /** 当前应用版本（用于更新界面展示） */
    currentVersion: '',
    /** 可用的新版本（null = 无更新） */
    updateInfo: null as UpdateInfo | null,
    /** 应用内环境变量（发布消息时可作动态值 ${env.key} 插入） */
    envVars: [] as EnvVar[],
    /** 定时发送抽屉（全局浮层，标题栏时钟入口） */
    timerDrawerOpen: false,
  }),
  getters: {
    /** 环境变量的 key→value 映射（动态值解析用） */
    envMap(state): Record<string, string> {
      const map: Record<string, string> = {}
      for (const v of state.envVars) map[v.key] = v.value
      return map
    },
  },
  actions: {
    toggleSidebar() {
      this.sidebarCollapsed = !this.sidebarCollapsed
      localStorage.setItem('dragonfly.sidebarCollapsed', this.sidebarCollapsed ? '1' : '0')
    },
    /** 检查更新；silent=false 时弹结果提示（手动检查用） */
    async checkForUpdate(silent = true): Promise<UpdateInfo | null> {
      const { t } = useI18n()
      try {
        const info = await api.checkUpdate()
        this.updateInfo = info
        if (info) this.currentVersion = info.currentVersion
        if (info && !silent) this.toast(t('update.newFound', { v: info.latestVersion }), 'success')
        if (!info && !silent) this.toast(t('update.upToDate'), 'success')
        return info
      } catch (e) {
        if (!silent) this.toast(`${t('update.failed')}: ${e}`, 'error')
        return null
      }
    },
    openConnForm(editing: ConnectionProfile | null = null) {
      this.connForm.editing = editing
      this.connForm.visible = true
    },
    toggleTimerDrawer() {
      this.timerDrawerOpen = !this.timerDrawerOpen
    },
    closeConnForm() {
      this.connForm.visible = false
      this.connForm.editing = null
    },
    async init() {
      if (this.inited) return
      this.inited = true
      try {
        this.settings = await api.settingsGet()
      } catch (e) {
        console.error('failed to load settings', e)
      }
      try {
        this.currentVersion = await api.currentVersion()
      } catch (e) {
        console.error('failed to load app version', e)
      }
      try {
        this.envVars = await api.envVarList()
      } catch (e) {
        console.error('failed to load env vars', e)
      }
      this.applyTheme()
      // 每次启动都自动检查更新（后台静默）
      const { t } = useI18n()
      this.checkForUpdate(true).then((info) => {
        if (info) this.toast(t('update.newFound', { v: info.latestVersion }), 'info', 6000)
      })
    },
    applyTheme() {
      document.documentElement.dataset.theme = this.settings.theme
    },
    async updateSettings(patch: Partial<AppSettings>) {
      try {
        this.settings = await api.settingsSet(patch)
        this.applyTheme()
      } catch (e) {
        this.toast(String(e), 'error')
      }
    },
    /** 环境变量：新增（key 重复由后端报错） */
    async addEnvVar(key: string, value: string): Promise<EnvVar | null> {
      try {
        const v = await api.envVarAdd(key, value)
        this.envVars.push(v)
        // key 排序与后端 list_env_vars 一致
        this.envVars.sort((a, b) => a.key.localeCompare(b.key))
        return v
      } catch (e) {
        this.toast(String(e), 'error')
        return null
      }
    },
    /** 环境变量：按 id 更新（失败 toast） */
    async updateEnvVar(id: number, key: string, value: string): Promise<boolean> {
      try {
        await api.envVarUpdate(id, key, value)
        const v = this.envVars.find((x) => x.id === id)
        if (v) {
          v.key = key
          v.value = value
          this.envVars.sort((a, b) => a.key.localeCompare(b.key))
        }
        return true
      } catch (e) {
        this.toast(String(e), 'error')
        return false
      }
    },
    /** 环境变量：删除 */
    async deleteEnvVar(id: number) {
      try {
        await api.envVarDelete(id)
        this.envVars = this.envVars.filter((v) => v.id !== id)
      } catch (e) {
        this.toast(String(e), 'error')
      }
    },
    toast(msg: string, type: Toast['type'] = 'info', duration = 3000) {
      const id = ++toastSeq
      this.toasts.push({ id, msg, type })
      setTimeout(() => {
        this.toasts = this.toasts.filter((t) => t.id !== id)
      }, duration)
    },
  },
})
