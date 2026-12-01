import {
  BookOpenIcon,
  BracketsCurlyIcon,
  DatabaseIcon,
  EyeIcon,
  FileCodeIcon,
  FlowArrowIcon,
  RobotIcon,
  ShieldCheckIcon,
  TableIcon
} from "@phosphor-icons/react";
import type { FileTreeModel } from "@/types/file";
import { detectFileType, FileType } from "@/utils/fileTypes";
import { NAME_COLLATOR } from "./constants";

// Helper to get clean object name (without extension)
export const getObjectName = (file: FileTreeModel): string => {
  const fileName = file.name;
  return fileName
    .replace(/\.test\.(yml|yaml)$/, "")
    .replace(/\.agentic\.(yml|yaml)$/, "")
    .replace(/\.(procedure|workflow|automation|app|view|topic|airway)\.(yml|yaml)$/, "")
    .replace(/\.(yml|yaml)$/, "");
};

export const getFileTypeIcon = (fileType: FileType, fileName?: string) => {
  switch (fileType) {
    case FileType.PROCEDURE:
    case FileType.AUTOMATION:
      return FlowArrowIcon;
    case FileType.ANALYTICS_AGENT:
      return RobotIcon;
    case FileType.PIPELINE:
      return DatabaseIcon;
    case FileType.VIEW:
      return EyeIcon;
    case FileType.TOPIC:
      return BookOpenIcon;
    case FileType.TEST:
      return ShieldCheckIcon;
    case FileType.SQL:
      return FileCodeIcon;
    default:
      if (fileName?.toLowerCase().endsWith(".json")) {
        return BracketsCurlyIcon;
      }
      if (fileName?.toLowerCase().endsWith(".csv")) {
        return TableIcon;
      }
      return null;
  }
};

interface GroupedObjects {
  automations: FileTreeModel[];
  pipelines: FileTreeModel[];
  agents: FileTreeModel[];
  tests: FileTreeModel[];
  semanticObjects: FileTreeModel[];
}

export const groupObjectsByType = (files: FileTreeModel[]): GroupedObjects => {
  const groups: GroupedObjects = {
    automations: [],
    pipelines: [],
    agents: [],
    tests: [],
    semanticObjects: []
  };

  files.forEach((file) => {
    if (file.is_dir) return;
    const fileType = detectFileType(file.path);

    switch (fileType) {
      case FileType.PROCEDURE:
      case FileType.AUTOMATION:
        groups.automations.push(file);
        break;
      case FileType.PIPELINE:
        groups.pipelines.push(file);
        break;
      case FileType.ANALYTICS_AGENT:
        groups.agents.push(file);
        break;
      case FileType.TEST:
        groups.tests.push(file);
        break;
      case FileType.VIEW:
      case FileType.TOPIC:
        groups.semanticObjects.push(file);
        break;
      // Not objects — absent from OBJECT_FILE_TYPES, so the Objects view never lists
      // them. Named rather than a `default` so a new FileType has to be placed here.
      case FileType.SQL:
      case FileType.MARKDOWN:
      case FileType.DEFAULT:
        break;
    }
  });

  groups.automations.sort((a, b) => NAME_COLLATOR.compare(a.name, b.name));
  groups.pipelines.sort((a, b) => NAME_COLLATOR.compare(a.name, b.name));
  groups.agents.sort((a, b) => NAME_COLLATOR.compare(a.name, b.name));
  groups.tests.sort((a, b) => NAME_COLLATOR.compare(a.name, b.name));
  groups.semanticObjects.sort((a, b) => NAME_COLLATOR.compare(a.name, b.name));

  return groups;
};
