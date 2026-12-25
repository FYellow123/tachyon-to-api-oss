import "@mantine/charts/styles.css";
import { mount } from "@ui/mount";
import icon from "../src-tauri/icons/icon.svg";
import App from "./App";
import { en } from "./i18n/en";
import { ja } from "./i18n/ja";
import { zh } from "./i18n/zh";

mount(<App />, icon, { en, ja, zh });
