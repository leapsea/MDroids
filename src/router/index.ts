import { createRouter, createWebHashHistory } from 'vue-router'

// hash 路由：投屏窗口通过 index.html#/control/<serial> 打开，dev 与打包后都可用
export const router = createRouter({
  history: createWebHashHistory(),
  routes: [
    { path: '/', redirect: '/devices' },
    { path: '/dashboard', component: () => import('../views/DashboardView.vue'), meta: { title: '仪表盘' } },
    { path: '/devices', component: () => import('../views/DevicesView.vue'), meta: { title: '设备' } },
    { path: '/apps', component: () => import('../views/AppsView.vue'), meta: { title: '应用管理' } },
    { path: '/files', component: () => import('../views/FilesView.vue'), meta: { title: '文件管理' } },
    { path: '/tasks', component: () => import('../views/TasksView.vue'), meta: { title: '定时任务' } },
    { path: '/discovery', component: () => import('../views/DiscoveryView.vue'), meta: { title: '设备发现' } },
    { path: '/settings', component: () => import('../views/SettingsView.vue'), meta: { title: '设置' } },
    { path: '/control/:serial', component: () => import('../views/ControlView.vue'), meta: { bare: true } },
  ],
})
