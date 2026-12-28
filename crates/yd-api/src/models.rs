use serde::{Deserialize, Serialize};

/// Ресурс Яндекс.Диска (публичный или свой). Поля по спецификации API
/// `GET /v1/disk/public/resources` и `GET /v1/disk/resources`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicMeta {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(rename = "type", default)]
    pub resource_type: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub md5: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub mime_type: Option<String>,
    #[serde(default)]
    pub created: Option<String>,
    #[serde(default)]
    pub modified: Option<String>,
    #[serde(default)]
    pub public_key: Option<String>,
    #[serde(default)]
    pub public_url: Option<String>,
    #[serde(rename = "_embedded", default)]
    pub embedded: Option<ResourceList>,
}

impl PublicMeta {
    pub fn is_dir(&self) -> bool {
        self.resource_type.as_deref() == Some("dir")
    }

    pub fn is_file(&self) -> bool {
        self.resource_type.as_deref() == Some("file")
    }
}

/// `_embedded` папки: элементы + пагинация.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceList {
    #[serde(default)]
    pub items: Vec<PublicMeta>,
    #[serde(default)]
    pub limit: u32,
    #[serde(default)]
    pub offset: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub path: Option<String>,
}

/// Ссылка (на скачивание/загрузку) из ответа API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Link {
    pub href: String,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub templated: Option<bool>,
    #[serde(default)]
    pub operation_id: Option<String>,
}

/// Ответ `GET /v1/disk`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    #[serde(default)]
    pub total_space: u64,
    #[serde(default)]
    pub used_space: u64,
    #[serde(default)]
    pub trashed_size: Option<u64>,
    #[serde(default)]
    pub user: Option<User>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

/// Операция API (ответа `operation_id`).
#[derive(Debug, Clone, Deserialize)]
pub struct OperationStatus {
    #[serde(default)]
    pub status: Option<String>,
}
