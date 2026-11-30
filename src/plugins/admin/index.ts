import { defineUiPlugin } from '../../platform/registry'

export const adminPlugin = defineUiPlugin({
  id: 'admin',
  requiresBackend: false,
  permissions: ['platform.admin', 'platform.plugins.manage', 'platform.tokens.manage'],
  nav: [],
  settingsPages: [
    { id: 'users', label: 'Users', href: '/settings/users', permission: 'users.write', order: 40 },
    {
      id: 'plugins',
      label: 'Plugins',
      href: '/settings/plugins',
      permission: 'platform.plugins.manage',
      order: 60,
    },
    {
      id: 'builder',
      label: 'Plugin builder',
      href: '/settings/builder',
      permission: 'platform.plugins.manage',
      order: 65,
    },
  ],
  reportPages: [],
  pages: [
    { path: '/settings/users', title: 'Users', permission: 'users.write', load: () => import('./screens/UsersPage.svelte') },
    {
      path: '/settings/plugins',
      title: 'Plugins',
      permission: 'platform.plugins.manage',
      load: () => import('./screens/PluginsPage.svelte'),
    },
    {
      path: '/settings/schema',
      title: 'Schema settings',
      permission: 'settings.write',
      load: () => import('../../platform/schema/SchemaSettingsPage.svelte'),
    },
    {
      path: '/settings/builder',
      title: 'Plugin builder',
      permission: 'platform.plugins.manage',
      load: () => import('./screens/PluginBuilder.svelte'),
    },
    {
      path: '/settings/plugin-ui',
      title: 'Sandbox UI',
      permission: 'platform.plugins.manage',
      load: () => import('./screens/PluginUiHost.svelte'),
    },
  ],
})
