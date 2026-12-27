import { AppProvider, useApp } from "./state/AppContext";
import { Sidebar } from "./components/Sidebar";
import { ExitGuard, ToastStack, TopBar } from "./components/Chrome";
import { DashboardPage } from "./pages/Dashboard";
import { NodesPage } from "./pages/Nodes";
import { SubscriptionsPage } from "./pages/Subscriptions";
import { RulesPage } from "./pages/Rules";
import { ConnectionsPage } from "./pages/Connections";
import { LogsPage } from "./pages/Logs";
import { SettingsPage } from "./pages/Settings";
import type { PageId } from "./lib/types";

function CurrentPage({ page }: { page: PageId }) {
  switch (page) {
    case "dashboard":
      return <DashboardPage />;
    case "nodes":
      return <NodesPage />;
    case "subscriptions":
      return <SubscriptionsPage />;
    case "rules":
      return <RulesPage />;
    case "connections":
      return <ConnectionsPage />;
    case "logs":
      return <LogsPage />;
    case "settings":
      return <SettingsPage />;
    default:
      return <DashboardPage />;
  }
}

function Shell() {
  const { page } = useApp();
  return (
    <div className="app-shell">
      <Sidebar />
      <main className="main">
        <TopBar />
        <div className="page-scroll">
          <div className="page-transition" key={page}>
            <CurrentPage page={page} />
          </div>
        </div>
      </main>
      <ToastStack />
      <ExitGuard />
    </div>
  );
}

export default function App() {
  return (
    <AppProvider>
      <Shell />
    </AppProvider>
  );
}
