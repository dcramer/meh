use agent_client_protocol_schema::v2::{
    AudioContent, BlobResourceContents, ContentBlock, EmbeddedResource, EmbeddedResourceResource,
    ImageContent, MediaType, ResourceLink, TextContent, TextResourceContents,
};
use meh_proto::content::{Block, Data, Looks};

const PLAIN_TEXT: &str = "text/plain";

pub fn to_acp(block: &Block) -> Option<ContentBlock> {
    let media = |mime: &str| MediaType::new(mime);
    Some(match block {
        Block::Text { text } => ContentBlock::Text(TextContent::new(text)),
        Block::Image {
            mime,
            data: Data::Base64(data),
            ..
        } => ContentBlock::Image(ImageContent::new(data, media(mime))),
        Block::Audio {
            mime,
            data: Data::Base64(data),
            ..
        } => ContentBlock::Audio(AudioContent::new(data, media(mime))),
        Block::ResourceLink {
            uri,
            name,
            mime,
            bytes,
            ..
        } => {
            let mut link = ResourceLink::new(name, uri);
            link.mime_type = mime.as_deref().map(media);
            link.size = *bytes;
            ContentBlock::ResourceLink(link)
        }
        Block::Resource {
            uri, mime, data, ..
        } => {
            let resource = match data {
                Data::Text(text) => EmbeddedResourceResource::TextResourceContents(
                    TextResourceContents::new(text, uri).mime_type(media(mime)),
                ),
                Data::Base64(blob) => EmbeddedResourceResource::BlobResourceContents(
                    BlobResourceContents::new(blob, uri).mime_type(media(mime)),
                ),
                _ => return None,
            };
            ContentBlock::Resource(EmbeddedResource::new(resource))
        }
        _ => return None,
    })
}

pub fn from_acp(block: &ContentBlock) -> Option<Block> {
    let mime = |mime: &MediaType| mime.as_ref().to_owned();
    Some(match block {
        ContentBlock::Text(text) => Block::text(&text.text),
        ContentBlock::Image(image) => Block::Image {
            mime: mime(&image.mime_type),
            data: Data::Base64(image.data.clone()),
            name: None,
            looks: Looks::default(),
        },
        ContentBlock::Audio(audio) => Block::Audio {
            mime: mime(&audio.mime_type),
            data: Data::Base64(audio.data.clone()),
            looks: Looks::default(),
        },
        ContentBlock::ResourceLink(link) => Block::ResourceLink {
            uri: link.uri.clone(),
            name: link.name.clone(),
            mime: link.mime_type.as_ref().map(mime),
            bytes: link.size,
            resource: None,
        },
        ContentBlock::Resource(resource) => {
            let (uri, its_mime, data) = match &resource.resource {
                EmbeddedResourceResource::TextResourceContents(text) => {
                    (&text.uri, &text.mime_type, Data::Text(text.text.clone()))
                }
                EmbeddedResourceResource::BlobResourceContents(blob) => {
                    (&blob.uri, &blob.mime_type, Data::Base64(blob.blob.clone()))
                }
                _ => return None,
            };
            Block::Resource {
                uri: uri.clone(),
                mime: its_mime
                    .as_ref()
                    .map_or_else(|| PLAIN_TEXT.to_owned(), mime),
                data,
                looks: Looks::default(),
                card: None,
            }
        }
        _ => return None,
    })
}

pub fn text_of(block: &ContentBlock) -> &str {
    match block {
        ContentBlock::Text(text) => &text.text,
        _ => "",
    }
}
