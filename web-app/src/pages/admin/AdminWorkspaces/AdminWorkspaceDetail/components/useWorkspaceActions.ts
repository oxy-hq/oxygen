import { useEffect, useState } from "react";
import { useNavigate } from "react-router-dom";
import {
  useDeleteAdminWorkspace,
  useRenameAdminWorkspace
} from "@/hooks/api/adminTenants/useAdminWorkspaces";
import ROUTES from "@/libs/utils/routes";
import type { AdminWorkspaceDetail } from "@/services/api/adminTenants";

/** Rename and delete for one workspace, with the dialog state each one needs. */
export const useWorkspaceActions = (detail: AdminWorkspaceDetail) => {
  const navigate = useNavigate();
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState("");
  const [confirmDelete, setConfirmDelete] = useState(false);
  const rename = useRenameAdminWorkspace();
  const remove = useDeleteAdminWorkspace();

  useEffect(() => {
    setName(detail.name);
  }, [detail]);

  const handleSave = () =>
    rename.mutate({ workspaceId: detail.id, name }, { onSuccess: () => setEditing(false) });

  const handleDelete = () => {
    remove.mutate(detail.id, {
      onSuccess: () => {
        setConfirmDelete(false);
        navigate(ROUTES.ADMIN.WORKSPACES);
      }
    });
  };

  return {
    editing,
    setEditing,
    name,
    setName,
    confirmDelete,
    setConfirmDelete,
    rename,
    remove,
    handleSave,
    handleDelete
  };
};

export type WorkspaceActions = ReturnType<typeof useWorkspaceActions>;
