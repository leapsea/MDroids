import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import { router } from './router'
import './style.css'

import { useTheme } from './stores/theme'

const pinia = createPinia()
// 挂载前先应用主题，避免首帧闪现错误配色
useTheme(pinia)
createApp(App).use(pinia).use(router).mount('#app')
