import { createRoot } from "react-dom/client";
import { ControlProfile } from "./ControlProfile";
import { useLocation } from "./navigation";
import { Plants } from "./Plants";
import { Stations } from "./Stations";
import { Telemetry } from "./Telemetry";
import { Workspace } from "./Workspace";
import { lang, languageOf, speak } from "./words";
import "./desk.css";

function App() {
  const url = useLocation();
  const wanted = languageOf(url);
  if (wanted !== lang || document.documentElement.lang !== wanted) speak(wanted);
  if (url.pathname === "/plants" || url.pathname === "/plant-check") return <Plants url={url} />;
  if (url.pathname === "/telemetry") return <Telemetry url={url} />;
  if (url.pathname === "/control-profile") return <ControlProfile />;
  if (url.pathname === "/stations") return <Stations url={url} />;
  return <Workspace url={url} />;
}

const root = document.getElementById("root");
if (root) createRoot(root).render(<App />);
