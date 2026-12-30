FROM node:24-slim
WORKDIR /app
COPY package.json ./
COPY src ./src
COPY public ./public
ENV PORT=8788
ENV ADDRESS=0.0.0.0
ENV DATA_FOLDER=/data
EXPOSE 8788
CMD ["node", "--experimental-strip-types", "src/node_server.ts"]
