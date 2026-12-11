import { Layout } from "./components/Layout";
import { Devices } from "./pages/Devices";
import { Destinations } from "./pages/Destinations";
import { Diagnostics } from "./pages/Diagnostics";
import { Secrets } from "./pages/Secrets";
import { Inbox } from "./pages/Inbox";
import { Overview } from "./pages/Overview";
import { Files } from "./pages/Files";
import { Plugins } from "./pages/Plugins";
import { Queue } from "./pages/Queue";
import { Rules } from "./pages/Rules";
import { Setup } from "./pages/Setup";
import { SignedOut } from "./pages/SignedOut";
import { isSignedOut, useInbox, useLiveUpdates, useStatus } from "./queries";
import { usePage } from "./router";

export function App() {
  const page = usePage();
  const status = useStatus(null);
  const signedOut = isSignedOut(status.error);
  const live = useLiveUpdates(!signedOut);
  const inbox = useInbox();
  if (signedOut) return <SignedOut />;
  return (
    <Layout
      page={page}
      device={status.data?.device}
      live={live}
      inbox={inbox.data?.items.length ?? 0}
    >
      {page === "/" && <Overview />}
      {page === "/files" && <Files />}
      {page === "/rules" && <Rules />}
      {page === "/queue" && <Queue />}
      {page === "/inbox" && <Inbox />}
      {page === "/devices" && <Devices />}
      {page === "/destinations" && <Destinations />}
      {page === "/secrets" && <Secrets />}
      {page === "/plugins" && <Plugins />}
      {page === "/diagnostics" && <Diagnostics />}
      {page === "/setup" && <Setup />}
    </Layout>
  );
}
